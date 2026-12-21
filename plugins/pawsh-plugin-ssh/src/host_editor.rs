//! Centered 480px macOS-style frosted Add / Edit SSH Host Z5 modal sheet
//! (`OverlayId("pawsh.ssh.host_editor")`) supporting comprehensive auth (Private Key, SSH Agent,
//! Password, YubiKey/FIDO2 Hardware Key), Agent Preference (Auto / System / 1Password / Custom /
//! Disabled), multi-hop `ProxyJump`, HTTP CONNECT / SOCKS5 proxy routing with vault-backed proxy
//! passwords, and Visual Environment Isolation tags (`Prod` / `Staging` / `Dev` / `Test` / `Sandbox` / `Custom`).

use crate::PLUGIN_ID;
use crate::state::{
    HostAgentChoice, HostAuthChoice, HostDraftField, HostEnvironmentChoice, HostProxyChoice,
    SshInputFocus, SshUiMessage, SshUiState, parse_certificate_files, parse_send_env,
    parse_set_env,
};
use gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    StatefulInteractiveElement, Styled, div, px,
};
use pawsh_plugin_api::HostAction;
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, Card, Checkbox, Chip, ControlSize, Divider, Modal,
    SecretInput, SectionHeader, SegmentedControl, SegmentedItem, SwatchPill, TextInput, Tone,
};
use pawsh_ui::motion::{MotionPolicy, SmoothScrollExt};
use pawsh_ui::{HostActionSink, IconName, ResolvedTheme, WorkspaceRenderView, rgb_to_hsla};
use std::path::Path;
use std::rc::Rc;

/// Renders the centered Z5 Add / Edit SSH Host modal sheet.
#[allow(clippy::too_many_arguments)]
pub fn render_host_editor_modal(
    ui_state: &SshUiState,
    vault_label: &str,
    has_saved_credential: bool,
    has_saved_proxy_password: bool,
    sync_enabled: bool,
    default_ssh_config_path: Option<&Path>,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme;
    let ct = &theme.components;
    let motion = view.effective_motion();
    let draft = &ui_state.host_draft;
    let is_editing = draft.editing_profile_id.is_some() || draft.original_ssh_alias.is_some();
    let invalid_field = draft
        .validation_error
        .as_ref()
        .and_then(|_| draft.invalid_field());

    let vw = f32::from(view.viewport_size.width);
    let vh = f32::from(view.viewport_size.height);
    let card_w = if vw.is_finite() && vw > 0.0 {
        (vw - 32.0).clamp(320.0, 480.0)
    } else {
        480.0
    };
    let modal_max_h = if vh.is_finite() && vh > 0.0 {
        (vh - 40.0).max(260.0)
    } else {
        700.0
    };
    let body_max_h = if vh.is_finite() && vh > 0.0 {
        (vh - 180.0).clamp(160.0, 500.0)
    } else {
        500.0
    };

    let dismiss_sink = Rc::clone(sink);
    let cancel_sink = Rc::clone(sink);
    let save_sink = Rc::clone(sink);

    let auth_selector = render_auth_segmented(draft.auth, view, motion, sink);

    let auth_detail: AnyElement = match draft.auth {
        HostAuthChoice::PrivateKey => div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(render_text_field(
                &view.t("ssh.editor.field_identity_file"),
                HostDraftField::IdentityFile,
                &draft.identity_file,
                "~/.ssh/id_ed25519",
                ui_state,
                invalid_field,
                theme,
                motion,
                sink,
            ))
            .child(render_secret_field(
                &view.t("ssh.editor.field_key_passphrase"),
                HostDraftField::Secret,
                &draft.secret_input,
                draft.secret_visible,
                &view.t(if has_saved_credential && !draft.clear_saved_secret {
                    "ssh.editor.placeholder_replace_passphrase"
                } else {
                    "ssh.editor.placeholder_passphrase"
                }),
                has_saved_credential,
                draft.clear_saved_secret,
                vault_label,
                &view.t_args("ssh.editor.hint_passphrase", &[("vault", vault_label)]),
                &view.t("ssh.editor.clear_passphrase_banner"),
                SshUiMessage::ToggleHostDraftSecretVisibility,
                SshUiMessage::ToggleHostDraftClearSavedSecret,
                ui_state,
                invalid_field,
                view,
                motion,
                sink,
            ))
            .into_any_element(),
        HostAuthChoice::Agent => Banner::new(
            "ssh-host-agent-info",
            view.t("ssh.editor.agent_info").into_owned(),
            ct,
        )
        .tone(Tone::Neutral)
        .motion(motion)
        .into_any_element(),
        HostAuthChoice::Password => render_secret_field(
            &view.t("ssh.editor.field_password"),
            HostDraftField::Secret,
            &draft.secret_input,
            draft.secret_visible,
            &view.t(if has_saved_credential && !draft.clear_saved_secret {
                "ssh.editor.placeholder_replace_password"
            } else {
                "ssh.editor.placeholder_password"
            }),
            has_saved_credential,
            draft.clear_saved_secret,
            vault_label,
            &view.t_args("ssh.editor.hint_password", &[("vault", vault_label)]),
            &view.t("ssh.editor.clear_password_banner"),
            SshUiMessage::ToggleHostDraftSecretVisibility,
            SshUiMessage::ToggleHostDraftClearSavedSecret,
            ui_state,
            invalid_field,
            view,
            motion,
            sink,
        ),
        HostAuthChoice::HardwareKey => {
            let res_sink = Rc::clone(sink);
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(render_text_field(
                    &view.t("ssh.editor.field_sk_path"),
                    HostDraftField::IdentityFile,
                    &draft.identity_file,
                    &view.t("ssh.editor.placeholder_sk_path"),
                    ui_state,
                    invalid_field,
                    theme,
                    motion,
                    sink,
                ))
                .child(
                    Checkbox::new(
                        "ssh-host-sk-resident-toggle",
                        draft.hardware_key_resident,
                        IconName::Check,
                        ct,
                    )
                    .label(view.t("ssh.editor.sk_resident_toggle").into_owned())
                    .motion(motion)
                    .on_toggle(move |window, cx| {
                        res_sink(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                SshUiMessage::ToggleHostDraftHardwareResident,
                            ),
                            window,
                            cx,
                        );
                    }),
                )
                .child(
                    Banner::new(
                        "ssh-host-sk-info",
                        view.t("ssh.editor.sk_info").into_owned(),
                        ct,
                    )
                    .tone(Tone::Neutral)
                    .motion(motion),
                )
                .into_any_element()
        }
    };

    // SSH Agent Preference section
    let mut agent_section = div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(SectionHeader::new(
            view.t("ssh.editor.section_agent").into_owned(),
            ct,
        ))
        .child(render_agent_selector(
            draft.agent_choice,
            view,
            motion,
            sink,
        ));
    if draft.agent_choice == HostAgentChoice::CustomPath {
        agent_section = agent_section.child(render_text_field(
            &view.t("ssh.editor.field_custom_agent"),
            HostDraftField::CustomAgentPath,
            &draft.custom_agent_path,
            &view.t("ssh.editor.placeholder_custom_agent"),
            ui_state,
            invalid_field,
            theme,
            motion,
            sink,
        ));
    }

    // ProxyJump + Proxy Routing section
    let mut routing_section = div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(SectionHeader::new(
            view.t("ssh.editor.section_routing").into_owned(),
            ct,
        ))
        .child(render_text_field(
            &view.t("ssh.editor.field_jump_host"),
            HostDraftField::JumpHost,
            &draft.jump_host,
            &view.t("ssh.editor.placeholder_jump_host"),
            ui_state,
            invalid_field,
            theme,
            motion,
            sink,
        ))
        .child(render_text_field(
            &view.t("ssh.editor.field_proxy_command"),
            HostDraftField::ProxyCommand,
            &draft.proxy_command,
            &view.t("ssh.editor.placeholder_proxy_command"),
            ui_state,
            invalid_field,
            theme,
            motion,
            sink,
        ))
        .child(render_proxy_selector(
            draft.proxy_choice,
            view,
            motion,
            sink,
        ));

    if draft.proxy_choice != HostProxyChoice::None {
        let default_port_ph = if draft.proxy_choice == HostProxyChoice::HttpConnect {
            "8080"
        } else {
            "1080"
        };
        routing_section = routing_section
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_end()
                    .gap(px(10.0))
                    .child(div().flex_1().min_w(px(0.0)).child(render_text_field(
                        &view.t("ssh.editor.field_proxy_host"),
                        HostDraftField::ProxyHost,
                        &draft.proxy_host,
                        &view.t("ssh.editor.placeholder_proxy_host"),
                        ui_state,
                        invalid_field,
                        theme,
                        motion,
                        sink,
                    )))
                    .child(div().w(px(96.0)).flex_shrink_0().child(render_text_field(
                        &view.t("ssh.editor.field_proxy_port"),
                        HostDraftField::ProxyPort,
                        &draft.proxy_port,
                        default_port_ph,
                        ui_state,
                        invalid_field,
                        theme,
                        motion,
                        sink,
                    ))),
            )
            .child(render_text_field(
                &view.t("ssh.editor.field_proxy_user"),
                HostDraftField::ProxyUsername,
                &draft.proxy_username,
                "proxyuser",
                ui_state,
                invalid_field,
                theme,
                motion,
                sink,
            ))
            .child(render_secret_field(
                &view.t("ssh.editor.field_proxy_password"),
                HostDraftField::ProxyPassword,
                &draft.proxy_password,
                draft.proxy_password_visible,
                &view.t(
                    if has_saved_proxy_password && !draft.clear_saved_proxy_password {
                        "ssh.editor.placeholder_replace_proxy_pw"
                    } else {
                        "ssh.editor.placeholder_proxy_pw"
                    },
                ),
                has_saved_proxy_password,
                draft.clear_saved_proxy_password,
                vault_label,
                &view.t_args("ssh.editor.hint_password", &[("vault", vault_label)]),
                &view.t("ssh.editor.clear_proxy_pw_banner"),
                SshUiMessage::ToggleHostDraftProxyPasswordVisibility,
                SshUiMessage::ToggleHostDraftClearSavedProxyPassword,
                ui_state,
                invalid_field,
                view,
                motion,
                sink,
            ));
    }

    // OpenSSH Parity & Environment section (CertificateFile, X11, SetEnv, SendEnv, GSSAPI, ForwardAgent)
    let mut active_openssh_badges: Vec<&'static str> = Vec::new();
    if !draft.proxy_command.trim().is_empty() {
        active_openssh_badges.push("ProxyCommand");
    }
    if !parse_certificate_files(&draft.certificate_files).is_empty() {
        active_openssh_badges.push("CertificateFile");
    }
    if draft.forward_agent {
        active_openssh_badges.push("ForwardAgent");
    }
    if draft.forward_x11 {
        active_openssh_badges.push("ForwardX11");
    }
    if draft.forward_x11_trusted {
        active_openssh_badges.push("ForwardX11Trusted");
    }
    if parse_set_env(&draft.set_env).is_ok_and(|v| !v.is_empty()) {
        active_openssh_badges.push("SetEnv");
    }
    if !parse_send_env(&draft.send_env).is_empty() {
        active_openssh_badges.push("SendEnv");
    }
    if draft.gssapi_authentication {
        active_openssh_badges.push("GSSAPI");
    }

    let fwd_agent_sink = Rc::clone(sink);
    let x11_sink = Rc::clone(sink);
    let x11_trusted_sink = Rc::clone(sink);
    let gssapi_sink = Rc::clone(sink);

    let mut openssh_section = div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(SectionHeader::new(
            view.t("ssh.editor.section_openssh").into_owned(),
            ct,
        ));

    if !active_openssh_badges.is_empty() {
        let mut badge_row = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(4.0));
        for lbl in &active_openssh_badges {
            badge_row = badge_row.child(Badge::new(*lbl, ct).tone(Tone::Accent));
        }
        openssh_section = openssh_section.child(badge_row);
    }

    openssh_section = openssh_section
        .child(render_text_field(
            &view.t("ssh.editor.field_certificate_files"),
            HostDraftField::CertificateFiles,
            &draft.certificate_files,
            &view.t("ssh.editor.placeholder_certificate_files"),
            ui_state,
            invalid_field,
            theme,
            motion,
            sink,
        ))
        .child(
            Checkbox::new(
                "ssh-host-forward-agent-toggle",
                draft.forward_agent,
                IconName::Check,
                ct,
            )
            .label(view.t("ssh.editor.forward_agent_toggle").into_owned())
            .motion(motion)
            .on_toggle(move |window, cx| {
                fwd_agent_sink(
                    HostAction::plugin_message(
                        PLUGIN_ID,
                        SshUiMessage::ToggleHostDraftForwardAgent,
                    ),
                    window,
                    cx,
                );
            }),
        )
        .child(
            Checkbox::new(
                "ssh-host-forward-x11-toggle",
                draft.forward_x11,
                IconName::Check,
                ct,
            )
            .label(view.t("ssh.editor.forward_x11_toggle").into_owned())
            .motion(motion)
            .on_toggle(move |window, cx| {
                x11_sink(
                    HostAction::plugin_message(PLUGIN_ID, SshUiMessage::ToggleHostDraftForwardX11),
                    window,
                    cx,
                );
            }),
        )
        .child(
            div().pl(px(18.0)).child(
                Checkbox::new(
                    "ssh-host-forward-x11-trusted-toggle",
                    draft.forward_x11_trusted,
                    IconName::Check,
                    ct,
                )
                .label(view.t("ssh.editor.forward_x11_trusted_toggle").into_owned())
                .motion(motion)
                .on_toggle(move |window, cx| {
                    x11_trusted_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            SshUiMessage::ToggleHostDraftForwardX11Trusted,
                        ),
                        window,
                        cx,
                    );
                }),
            ),
        )
        .child(
            Checkbox::new(
                "ssh-host-gssapi-auth-toggle",
                draft.gssapi_authentication,
                IconName::Check,
                ct,
            )
            .label(view.t("ssh.editor.gssapi_auth_toggle").into_owned())
            .motion(motion)
            .on_toggle(move |window, cx| {
                gssapi_sink(
                    HostAction::plugin_message(PLUGIN_ID, SshUiMessage::ToggleHostDraftGssapiAuth),
                    window,
                    cx,
                );
            }),
        );

    if draft.gssapi_authentication {
        let gssapi_del_sink = Rc::clone(sink);
        openssh_section = openssh_section.child(
            div().pl(px(18.0)).child(
                Checkbox::new(
                    "ssh-host-gssapi-delegate-toggle",
                    draft.gssapi_delegate_credentials,
                    IconName::Check,
                    ct,
                )
                .label(view.t("ssh.editor.gssapi_delegate_toggle").into_owned())
                .motion(motion)
                .on_toggle(move |window, cx| {
                    gssapi_del_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            SshUiMessage::ToggleHostDraftGssapiDelegate,
                        ),
                        window,
                        cx,
                    );
                }),
            ),
        );
    }

    openssh_section = openssh_section
        .child(render_text_field(
            &view.t("ssh.editor.field_set_env"),
            HostDraftField::SetEnv,
            &draft.set_env,
            &view.t("ssh.editor.placeholder_set_env"),
            ui_state,
            invalid_field,
            theme,
            motion,
            sink,
        ))
        .child(render_text_field(
            &view.t("ssh.editor.field_send_env"),
            HostDraftField::SendEnv,
            &draft.send_env,
            &view.t("ssh.editor.placeholder_send_env"),
            ui_state,
            invalid_field,
            theme,
            motion,
            sink,
        ));

    // Environment Isolation Tag section (Feature 15)
    let mut env_section = div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(SectionHeader::new(
            view.t("ssh.editor.section_environment").into_owned(),
            ct,
        ))
        .child(render_env_selector(draft.env_choice, view, motion, sink));

    if draft.env_choice != HostEnvironmentChoice::None {
        if draft.env_choice == HostEnvironmentChoice::Custom {
            env_section = env_section.child(render_text_field(
                &view.t("ssh.editor.field_env_label"),
                HostDraftField::EnvCustomLabel,
                &draft.env_custom_label,
                &view.t("ssh.editor.placeholder_env_label"),
                ui_state,
                invalid_field,
                theme,
                motion,
                sink,
            ));
        }
        env_section = env_section.child(
            div()
                .w_full()
                .flex()
                .flex_row()
                .items_end()
                .gap(px(10.0))
                .child(div().flex_1().min_w(px(0.0)).child(render_text_field(
                    &view.t("ssh.editor.field_env_color"),
                    HostDraftField::EnvCustomColor,
                    &draft.env_custom_color,
                    &view.t("ssh.editor.placeholder_env_color"),
                    ui_state,
                    invalid_field,
                    theme,
                    motion,
                    sink,
                )))
                .child(div().flex_1().min_w(px(0.0)).child(render_text_field(
                    &view.t("ssh.editor.field_env_watermark"),
                    HostDraftField::EnvWatermark,
                    &draft.env_watermark,
                    &view.t("ssh.editor.placeholder_env_watermark"),
                    ui_state,
                    invalid_field,
                    theme,
                    motion,
                    sink,
                ))),
        );
    }

    let fav_sink = Rc::clone(sink);
    let tag_fav_row = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(render_color_tag_picker(
            draft.color_tag.as_deref(),
            &view.t("ssh.editor.label_tag"),
            theme,
            motion,
            sink,
        ))
        .child(
            Chip::new(
                "ssh-host-editor-favorite",
                view.t("ssh.editor.favorite").into_owned(),
                ct,
            )
            .icon(IconName::Star)
            .tone(Tone::Warning)
            .active(draft.favorite)
            .bordered(true)
            .size(ControlSize::Sm)
            .motion(motion)
            .on_click(move |window, cx| {
                fav_sink(
                    HostAction::plugin_message(PLUGIN_ID, SshUiMessage::ToggleHostDraftFavorite),
                    window,
                    cx,
                );
            }),
        );

    let mut body = div()
        .id("ssh-host-editor-body")
        .min_h_0()
        .max_h(px(body_max_h))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(render_text_field(
            &view.t("ssh.editor.field_name"),
            HostDraftField::Name,
            &draft.name,
            &view.t("ssh.editor.placeholder_name"),
            ui_state,
            invalid_field,
            theme,
            motion,
            sink,
        ))
        .child(
            div()
                .w_full()
                .flex()
                .flex_row()
                .items_end()
                .gap(px(10.0))
                .child(div().flex_1().min_w(px(0.0)).child(render_text_field(
                    &view.t("ssh.editor.field_hostname"),
                    HostDraftField::Hostname,
                    &draft.hostname,
                    &view.t("ssh.editor.placeholder_hostname"),
                    ui_state,
                    invalid_field,
                    theme,
                    motion,
                    sink,
                )))
                .child(div().w(px(96.0)).flex_shrink_0().child(render_text_field(
                    &view.t("ssh.editor.field_port"),
                    HostDraftField::Port,
                    &draft.port,
                    "22",
                    ui_state,
                    invalid_field,
                    theme,
                    motion,
                    sink,
                ))),
        )
        .child(
            div()
                .w_full()
                .flex()
                .flex_row()
                .items_end()
                .gap(px(10.0))
                .child(div().flex_1().min_w(px(0.0)).child(render_text_field(
                    &view.t("ssh.editor.field_username"),
                    HostDraftField::Username,
                    &draft.username,
                    "ubuntu",
                    ui_state,
                    invalid_field,
                    theme,
                    motion,
                    sink,
                )))
                .child(div().w(px(148.0)).flex_shrink_0().child(render_text_field(
                    &view.t("ssh.editor.field_group"),
                    HostDraftField::Group,
                    &draft.group,
                    &view.t("ssh.editor.placeholder_group"),
                    ui_state,
                    invalid_field,
                    theme,
                    motion,
                    sink,
                ))),
        )
        .child(Divider::horizontal(ct))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(SectionHeader::new(
                    view.t("ssh.editor.section_auth").into_owned(),
                    ct,
                ))
                .child(auth_selector)
                .child(auth_detail),
        )
        .child(Divider::horizontal(ct))
        .child(agent_section)
        .child(Divider::horizontal(ct))
        .child(routing_section)
        .child(Divider::horizontal(ct))
        .child(openssh_section)
        .child(Divider::horizontal(ct))
        .child(env_section)
        .child(tag_fav_row);

    if sync_enabled {
        let preview_alias = pawsh_ssh::derive_ssh_config_alias(&draft.name, &draft.hostname);
        let file_label = draft
            .ssh_config_file
            .as_deref()
            .or(default_ssh_config_path)
            .and_then(|p| p.file_name().and_then(|n| n.to_str()))
            .unwrap_or("config");
        let sync_desc = view.t_args(
            "ssh.editor.sync_ssh_config_desc",
            &[("alias", &preview_alias), ("file", file_label)],
        );
        let sync_on = draft.sync_with_ssh_config;
        let sync_sink = Rc::clone(sink);

        let sync_card = Card::new(ct)
            .tone(if sync_on { Tone::Accent } else { Tone::Neutral })
            .padding(9.0)
            .motion(motion)
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        Checkbox::new("ssh-host-editor-sync-toggle", sync_on, IconName::Check, ct)
                            .label(view.t("ssh.editor.sync_ssh_config_title").into_owned())
                            .motion(motion)
                            .on_toggle(move |window, cx| {
                                sync_sink(
                                    HostAction::plugin_message(
                                        PLUGIN_ID,
                                        SshUiMessage::ToggleHostDraftSyncSshConfig,
                                    ),
                                    window,
                                    cx,
                                );
                            }),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .pl(px(24.0))
                            .text_size(px(10.5))
                            .text_color(theme.text_muted)
                            .child(sync_desc),
                    ),
            );
        body = body.child(sync_card);
    }

    body = body.child(render_text_field(
        &view.t("ssh.editor.field_startup_cmd"),
        HostDraftField::StartupCommand,
        &draft.startup_command,
        &view.t("ssh.editor.placeholder_startup_cmd"),
        ui_state,
        invalid_field,
        theme,
        motion,
        sink,
    ));

    // Footer
    let left_footer: AnyElement = if let Some(edit_id) = draft.editing_profile_id.clone() {
        let del_sink = Rc::clone(sink);
        Button::new(
            "ssh-host-editor-delete",
            view.t("ssh.editor.delete").into_owned(),
            ct,
        )
        .variant(ButtonVariant::DangerOutline)
        .size(ControlSize::Md)
        .icon(IconName::Trash)
        .motion(motion)
        .on_click(move |window, cx| {
            del_sink(
                HostAction::plugin_message(PLUGIN_ID, SshUiMessage::DeleteProfile(edit_id.clone())),
                window,
                cx,
            );
        })
        .into_any_element()
    } else {
        div()
            .flex_1()
            .min_w_0()
            .text_size(px(11.0))
            .text_color(theme.text_muted)
            .truncate()
            .child(view.t("ssh.editor.footer_hint").into_owned())
            .into_any_element()
    };

    let footer = div()
        .w_full()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(left_footer)
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(
                    Button::new(
                        "ssh-host-editor-cancel",
                        view.t("ssh.editor.cancel").into_owned(),
                        ct,
                    )
                    .variant(ButtonVariant::Secondary)
                    .size(ControlSize::Md)
                    .motion(motion)
                    .on_click(move |window, cx| {
                        cancel_sink(
                            HostAction::plugin_message(PLUGIN_ID, SshUiMessage::CancelHostEditor),
                            window,
                            cx,
                        );
                    }),
                )
                .child(
                    Button::new(
                        "ssh-host-editor-save",
                        if is_editing {
                            view.t("ssh.editor.save_changes").into_owned()
                        } else {
                            view.t("ssh.editor.save_host").into_owned()
                        },
                        ct,
                    )
                    .variant(ButtonVariant::Primary)
                    .size(ControlSize::Md)
                    .motion(motion)
                    .on_click(move |window, cx| {
                        save_sink(
                            HostAction::plugin_message(PLUGIN_ID, SshUiMessage::SubmitHostEditor),
                            window,
                            cx,
                        );
                    }),
                ),
        );

    let title = if is_editing {
        view.t("ssh.editor.title_edit").into_owned()
    } else {
        view.t("ssh.editor.title_new").into_owned()
    };

    let exiting = view
        .active_overlay
        .is_none_or(|id| id.as_str() != crate::OVERLAY_HOST_EDITOR);

    let mut modal = Modal::new("ssh-host-editor-card-enter", ct)
        .width(card_w)
        .max_width(480.0)
        .max_height(modal_max_h)
        .icon(IconName::Server)
        .title(title)
        .close_icon(IconName::Close)
        .close_tooltip(view.t("ssh.tooltip.close").into_owned())
        .motion(motion)
        .footer(footer)
        .child(body.smooth_scroll());

    if let Some(err) = &draft.validation_error {
        modal = modal.child(
            div().flex_shrink_0().pt(px(2.0)).child(
                Banner::new("ssh-host-validation-error", err.clone(), ct)
                    .tone(Tone::Danger)
                    .motion(motion),
            ),
        );
    }

    if !exiting {
        modal = modal.on_dismiss(move |window, cx| {
            dismiss_sink(
                HostAction::plugin_message(PLUGIN_ID, SshUiMessage::CancelHostEditor),
                window,
                cx,
            );
        });
    }

    let mut wrapper = div().id("ssh-host-editor-scrim").absolute().inset_0();
    if !exiting {
        wrapper = wrapper
            .occlude()
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation());
    }
    wrapper.child(modal).into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_text_field(
    label: &str,
    field: HostDraftField,
    value: &str,
    placeholder: &str,
    ui_state: &SshUiState,
    invalid_field: Option<HostDraftField>,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &theme.components;
    let focus = SshInputFocus::HostDraft(field);
    let is_focused = ui_state.focused_input == Some(focus);
    let is_invalid = invalid_field == Some(field);
    let (sel_anchor, sel_cursor) = ui_state.input_selection(focus);
    let focus_sink = Rc::clone(sink);
    let sel_sink = Rc::clone(sink);

    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(
            div()
                .w_full()
                .min_w_0()
                .whitespace_nowrap()
                .truncate()
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if is_invalid {
                    theme.danger
                } else if is_focused {
                    theme.accent
                } else {
                    theme.text_muted
                })
                .child(label.to_string()),
        )
        .child(
            TextInput::new(("ssh-host-field", field as usize), value.to_string(), ct)
                .selection(sel_anchor, sel_cursor)
                .placeholder(placeholder.to_string())
                .focused(is_focused)
                .invalid(is_invalid)
                .size(ControlSize::Md)
                .motion(motion)
                .on_focus(move |window, cx| {
                    focus_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            SshUiMessage::FocusInput(Some(focus)),
                        ),
                        window,
                        cx,
                    );
                })
                .on_selection_change(move |anchor, cursor, window, cx| {
                    sel_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            SshUiMessage::SetInputSelection {
                                focus,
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

#[allow(clippy::too_many_arguments)]
fn render_secret_field(
    label: &str,
    field: HostDraftField,
    value: &str,
    visible: bool,
    placeholder: &str,
    has_saved_credential: bool,
    clear_saved: bool,
    vault_label: &str,
    hint_text: &str,
    clear_banner_text: &str,
    toggle_vis_msg: SshUiMessage,
    toggle_clear_msg: SshUiMessage,
    ui_state: &SshUiState,
    invalid_field: Option<HostDraftField>,
    view: &WorkspaceRenderView<'_>,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme;
    let ct = &theme.components;
    let focus = SshInputFocus::HostDraft(field);
    let is_focused = ui_state.focused_input == Some(focus);
    let is_invalid = invalid_field == Some(field);
    let (sel_anchor, sel_cursor) = ui_state.input_selection(focus);
    let focus_sink = Rc::clone(sink);
    let sel_sink = Rc::clone(sink);
    let toggle_vis_sink = Rc::clone(sink);

    let mut container = div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(5.0))
        .child(
            div()
                .w_full()
                .min_w_0()
                .whitespace_nowrap()
                .truncate()
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if is_invalid {
                    theme.danger
                } else if is_focused {
                    theme.accent
                } else {
                    theme.text_muted
                })
                .child(label.to_string()),
        )
        .child(
            SecretInput::new(
                ("ssh-host-field", field as usize),
                value.to_string(),
                visible,
                IconName::Eye,
                IconName::EyeOff,
                ct,
            )
            .selection(sel_anchor, sel_cursor)
            .placeholder(placeholder.to_string())
            .focused(is_focused)
            .invalid(is_invalid)
            .size(ControlSize::Md)
            .reveal_tooltips(
                view.t("ssh.tooltip.show_secret").into_owned(),
                view.t("ssh.tooltip.hide_secret").into_owned(),
            )
            .motion(motion)
            .on_focus(move |window, cx| {
                focus_sink(
                    HostAction::plugin_message(PLUGIN_ID, SshUiMessage::FocusInput(Some(focus))),
                    window,
                    cx,
                );
            })
            .on_selection_change(move |anchor, cursor, window, cx| {
                sel_sink(
                    HostAction::plugin_message(
                        PLUGIN_ID,
                        SshUiMessage::SetInputSelection {
                            focus,
                            anchor,
                            cursor,
                        },
                    ),
                    window,
                    cx,
                );
            })
            .on_toggle_reveal(move |window, cx| {
                toggle_vis_sink(
                    HostAction::plugin_message(PLUGIN_ID, toggle_vis_msg.clone()),
                    window,
                    cx,
                );
            }),
        );

    if has_saved_credential && value.is_empty() {
        let clear_sink = Rc::clone(sink);
        if clear_saved {
            container = container.child(
                Banner::new(
                    ("ssh-host-secret-undo", field as usize),
                    clear_banner_text.to_string(),
                    ct,
                )
                .tone(Tone::Warning)
                .motion(motion)
                .action(
                    view.t("ssh.editor.undo").into_owned(),
                    move |window, cx| {
                        clear_sink(
                            HostAction::plugin_message(PLUGIN_ID, toggle_clear_msg.clone()),
                            window,
                            cx,
                        );
                    },
                ),
            );
        } else {
            container = container.child(
                Banner::new(
                    ("ssh-host-secret-clr", field as usize),
                    view.t_args("ssh.editor.saved_in_vault", &[("vault", vault_label)]),
                    ct,
                )
                .tone(Tone::Accent)
                .icon(IconName::Lock)
                .motion(motion)
                .action(
                    view.t("ssh.editor.clear").into_owned(),
                    move |window, cx| {
                        clear_sink(
                            HostAction::plugin_message(PLUGIN_ID, toggle_clear_msg.clone()),
                            window,
                            cx,
                        );
                    },
                ),
            );
        }
    } else {
        container = container.child(
            div()
                .text_size(px(11.0))
                .text_color(theme.text_muted)
                .child(hint_text.to_string()),
        );
    }

    container.into_any_element()
}

fn render_auth_segmented(
    current: HostAuthChoice,
    view: &WorkspaceRenderView<'_>,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let choices = [
        HostAuthChoice::PrivateKey,
        HostAuthChoice::Agent,
        HostAuthChoice::Password,
        HostAuthChoice::HardwareKey,
    ];
    let active_idx = choices.iter().position(|&c| c == current).unwrap_or(0);
    let items = vec![
        SegmentedItem::new(view.t("ssh.editor.auth_private_key").into_owned()).icon(IconName::Key),
        SegmentedItem::new(view.t("ssh.editor.auth_agent").into_owned()).icon(IconName::Terminal),
        SegmentedItem::new(view.t("ssh.editor.auth_password").into_owned()).icon(IconName::Lock),
        SegmentedItem::new(view.t("ssh.editor.auth_hardware_key").into_owned())
            .icon(IconName::ShieldAlert),
    ];
    let act_sink = Rc::clone(sink);

    SegmentedControl::new("ssh-host-auth-seg", items, active_idx, ct)
        .size(ControlSize::Sm)
        .motion(motion)
        .on_change(move |idx, window, cx| {
            if let Some(&choice) = choices.get(idx) {
                act_sink(
                    HostAction::plugin_message(PLUGIN_ID, SshUiMessage::SetHostDraftAuth(choice)),
                    window,
                    cx,
                );
            }
        })
        .into_any_element()
}

fn render_agent_selector(
    current: HostAgentChoice,
    view: &WorkspaceRenderView<'_>,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let choices = [
        HostAgentChoice::Auto,
        HostAgentChoice::System,
        HostAgentChoice::OnePassword,
        HostAgentChoice::CustomPath,
        HostAgentChoice::Disabled,
    ];
    let active_idx = choices.iter().position(|&c| c == current).unwrap_or(0);
    let items = vec![
        SegmentedItem::new(view.t("ssh.editor.agent_auto").into_owned()),
        SegmentedItem::new(view.t("ssh.editor.agent_system").into_owned()),
        SegmentedItem::new(view.t("ssh.editor.agent_1password").into_owned()),
        SegmentedItem::new(view.t("ssh.editor.agent_custom").into_owned()),
        SegmentedItem::new(view.t("ssh.editor.agent_disabled").into_owned()),
    ];
    let act_sink = Rc::clone(sink);

    SegmentedControl::new("ssh-host-agent-seg", items, active_idx, ct)
        .size(ControlSize::Sm)
        .motion(motion)
        .on_change(move |idx, window, cx| {
            if let Some(&choice) = choices.get(idx) {
                act_sink(
                    HostAction::plugin_message(PLUGIN_ID, SshUiMessage::SetHostDraftAgent(choice)),
                    window,
                    cx,
                );
            }
        })
        .into_any_element()
}

fn render_proxy_selector(
    current: HostProxyChoice,
    view: &WorkspaceRenderView<'_>,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let choices = [
        HostProxyChoice::None,
        HostProxyChoice::HttpConnect,
        HostProxyChoice::Socks5,
    ];
    let active_idx = choices.iter().position(|&c| c == current).unwrap_or(0);
    let items = vec![
        SegmentedItem::new(view.t("ssh.editor.proxy_none").into_owned()),
        SegmentedItem::new(view.t("ssh.editor.proxy_http").into_owned()),
        SegmentedItem::new(view.t("ssh.editor.proxy_socks5").into_owned()),
    ];
    let act_sink = Rc::clone(sink);

    SegmentedControl::new("ssh-host-proxy-seg", items, active_idx, ct)
        .size(ControlSize::Sm)
        .motion(motion)
        .on_change(move |idx, window, cx| {
            if let Some(&choice) = choices.get(idx) {
                act_sink(
                    HostAction::plugin_message(PLUGIN_ID, SshUiMessage::SetHostDraftProxy(choice)),
                    window,
                    cx,
                );
            }
        })
        .into_any_element()
}

fn render_env_selector(
    current: HostEnvironmentChoice,
    view: &WorkspaceRenderView<'_>,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme;
    let ct = &theme.components;
    let options = [
        (
            HostEnvironmentChoice::None,
            view.t("ssh.editor.env_none"),
            theme.text_muted,
        ),
        (
            HostEnvironmentChoice::Production,
            view.t("ssh.editor.env_prod"),
            theme.danger,
        ),
        (
            HostEnvironmentChoice::Staging,
            view.t("ssh.editor.env_staging"),
            theme.warning,
        ),
        (
            HostEnvironmentChoice::Development,
            view.t("ssh.editor.env_dev"),
            theme.success,
        ),
        (
            HostEnvironmentChoice::Testing,
            view.t("ssh.editor.env_testing"),
            theme.accent,
        ),
        (
            HostEnvironmentChoice::Sandbox,
            view.t("ssh.editor.env_sandbox"),
            rgb_to_hsla(theme.palette.ansi.magenta, 1.0),
        ),
        (
            HostEnvironmentChoice::Custom,
            view.t("ssh.editor.env_custom"),
            theme.text,
        ),
    ];

    let mut row = div().flex().flex_row().flex_wrap().gap(px(4.0));
    for (choice, label, dot_color) in options {
        let active = current == choice;
        let act_sink = Rc::clone(sink);
        row = row.child(
            SwatchPill::new(("ssh-host-env", choice as usize), dot_color, active, ct)
                .label(label.into_owned())
                .motion(motion)
                .on_click(move |window, cx| {
                    act_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            SshUiMessage::SetHostDraftEnvironment(choice),
                        ),
                        window,
                        cx,
                    );
                }),
        );
    }

    row.into_any_element()
}

fn render_color_tag_picker(
    current: Option<&str>,
    label: &str,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &theme.components;
    let swatches: [(Option<&'static str>, gpui::Hsla); 6] = [
        (None, rgb_to_hsla(theme.palette.colors.text_muted, 0.45)),
        (Some("accent"), theme.accent),
        (Some("success"), theme.success),
        (Some("warning"), theme.warning),
        (Some("danger"), theme.danger),
        (
            Some("magenta"),
            rgb_to_hsla(theme.palette.ansi.magenta, 1.0),
        ),
    ];

    let mut row = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(5.0))
        .child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_size(px(11.0))
                .text_color(theme.text_muted)
                .child(label.to_string()),
        );

    for (idx, (tag_name, color)) in swatches.into_iter().enumerate() {
        let selected = current == tag_name;
        let act_sink = Rc::clone(sink);
        let owned_tag = tag_name.map(str::to_string);

        row = row.child(
            SwatchPill::new(("ssh-host-tag", idx), color, selected, ct)
                .check_icon(IconName::Check)
                .motion(motion)
                .on_click(move |window, cx| {
                    act_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            SshUiMessage::SetHostDraftColorTag(owned_tag.clone()),
                        ),
                        window,
                        cx,
                    );
                }),
        );
    }

    row.into_any_element()
}
