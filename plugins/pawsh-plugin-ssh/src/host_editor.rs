//! Centered 480px macOS-style frosted Add / Edit SSH Host Z5 modal sheet
//! (`OverlayId("pawsh.ssh.host_editor")`) supporting comprehensive auth (Private Key, SSH Agent,
//! Password, YubiKey/FIDO2 Hardware Key), Agent Preference (Auto / System / 1Password / Custom /
//! Disabled), multi-hop `ProxyJump`, HTTP CONNECT / SOCKS5 proxy routing with vault-backed proxy
//! passwords, and Visual Environment Isolation tags (`Prod` / `Staging` / `Dev` / `Test` / `Sandbox` / `Custom`).

use crate::i18n::SshKey;
use crate::session_banner::render_legacy_compat_badge;
use crate::state::{
    HostAgentChoice, HostAuthChoice, HostDraftField, HostEnvironmentChoice, HostProxyChoice,
    SshInputFocus, SshUiMessage, SshUiState,
};
use crate::ui_plugin::ACTIONS;
use gpui_kit::{
    AnyElement, InteractiveElement, IntoElement, MouseButton, ParentElement, SharedString, Styled,
    div, px,
};
use pawsh_ssh::RemoteShellIntegrationMode;
use pawsh_ui::components::{
    Banner, Button, ButtonVariant, Card, Checkbox, Chip, ControlSize, Divider, Modal, SecretInput,
    SectionHeader, SegmentedControl, SegmentedItem, SwatchPill, TextInput, Tone,
};
use pawsh_ui::motion::MotionPolicy;
use pawsh_ui::ui_rem;
use pawsh_ui::{
    FormField, HostActionSink, IconName, ResolvedTheme, WorkspaceRenderView, browse_file_input_row,
    browse_multiple_files_input_row, labeled_input, rgb_to_hsla,
};
use std::path::Path;
use std::rc::Rc;

/// Renders the centered Z5 Add / Edit SSH Host modal sheet.
#[allow(
    clippy::too_many_arguments,
    reason = "host editor modal renderer accepts UI state, vault metadata, saved-credential flags, sync config, view, and sink"
)]
pub fn render_host_editor_modal(
    ui_state: &SshUiState,
    vault_label: &str,
    has_saved_credential: bool,
    has_saved_proxy_password: bool,
    has_saved_totp_secret: bool,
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

    let card_w = 560.0_f32;
    let modal_max_h = 680.0_f32;

    let dismiss_sink = Rc::clone(sink);
    let cancel_sink = Rc::clone(sink);
    let save_sink = Rc::clone(sink);

    let auth_selector = render_auth_segmented(draft.auth, view, motion, sink);

    let auth_detail: AnyElement = match draft.auth {
        HostAuthChoice::PrivateKey => div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(render_path_field(
                view.msg(SshKey::EditorFieldIdentityFile),
                HostDraftField::IdentityFile,
                &draft.identity_file,
                SharedString::new_static("~/.ssh/id_ed25519"),
                false,
                ui_state,
                invalid_field,
                view,
                motion,
                sink,
            ))
            .child(render_secret_field(
                view.msg(SshKey::EditorFieldKeyPassphrase),
                HostDraftField::Secret,
                &draft.secret_input,
                draft.secret_visible,
                view.msg(if has_saved_credential && !draft.clear_saved_secret {
                    SshKey::EditorPlaceholderReplacePassphrase
                } else {
                    SshKey::EditorPlaceholderPassphrase
                }),
                has_saved_credential,
                draft.clear_saved_secret,
                vault_label,
                view.msg(SshKey::EditorClearPassphraseBanner),
                SshUiMessage::ToggleHostDraftSecretVisibility,
                SshUiMessage::ToggleHostDraftClearSavedSecret,
                ui_state,
                invalid_field,
                view,
                motion,
                sink,
            ))
            .into_any_element(),
        HostAuthChoice::Agent => div().into_any_element(),
        HostAuthChoice::Password => render_secret_field(
            view.msg(SshKey::EditorFieldPassword),
            HostDraftField::Secret,
            &draft.secret_input,
            draft.secret_visible,
            view.msg(if has_saved_credential && !draft.clear_saved_secret {
                SshKey::EditorPlaceholderReplacePassword
            } else {
                SshKey::EditorPlaceholderPassword
            }),
            has_saved_credential,
            draft.clear_saved_secret,
            vault_label,
            view.msg(SshKey::EditorClearPasswordBanner),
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
                .child(render_path_field(
                    view.msg(SshKey::EditorFieldSkPath),
                    HostDraftField::IdentityFile,
                    &draft.identity_file,
                    view.msg(SshKey::EditorPlaceholderSkPath),
                    false,
                    ui_state,
                    invalid_field,
                    view,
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
                    .label(view.msg(SshKey::EditorSkResidentToggle))
                    .motion(motion)
                    .on_toggle(move |window, cx| {
                        res_sink(
                            ACTIONS.message(SshUiMessage::ToggleHostDraftHardwareResident),
                            window,
                            cx,
                        );
                    }),
                )
                .into_any_element()
        }
    };

    // SSH Agent Preference section
    let mut agent_section = div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(SectionHeader::new(view.msg(SshKey::EditorSectionAgent), ct))
        .child(render_agent_selector(
            draft.agent_choice,
            view,
            motion,
            sink,
        ));
    if draft.agent_choice == HostAgentChoice::CustomPath {
        agent_section = agent_section.child(render_path_field(
            view.msg(SshKey::EditorFieldCustomAgent),
            HostDraftField::CustomAgentPath,
            &draft.custom_agent_path,
            view.msg(SshKey::EditorPlaceholderCustomAgent),
            false,
            ui_state,
            invalid_field,
            view,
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
            view.msg(SshKey::EditorSectionRouting),
            ct,
        ))
        .child(render_text_field(
            view.msg(SshKey::EditorFieldJumpHost),
            HostDraftField::JumpHost,
            &draft.jump_host,
            view.msg(SshKey::EditorPlaceholderJumpHost),
            ui_state,
            invalid_field,
            theme,
            motion,
            sink,
        ))
        .child(render_text_field(
            view.msg(SshKey::EditorFieldProxyCommand),
            HostDraftField::ProxyCommand,
            &draft.proxy_command,
            view.msg(SshKey::EditorPlaceholderProxyCommand),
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
            SharedString::new_static("8080")
        } else {
            SharedString::new_static("1080")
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
                        view.msg(SshKey::EditorFieldProxyHost),
                        HostDraftField::ProxyHost,
                        &draft.proxy_host,
                        view.msg(SshKey::EditorPlaceholderProxyHost),
                        ui_state,
                        invalid_field,
                        theme,
                        motion,
                        sink,
                    )))
                    .child(
                        div()
                            .w(ui_rem(104.0))
                            .flex_shrink_0()
                            .child(render_text_field(
                                view.msg(SshKey::EditorFieldProxyPort),
                                HostDraftField::ProxyPort,
                                &draft.proxy_port,
                                default_port_ph,
                                ui_state,
                                invalid_field,
                                theme,
                                motion,
                                sink,
                            )),
                    ),
            )
            .child(render_text_field(
                view.msg(SshKey::EditorFieldProxyUser),
                HostDraftField::ProxyUsername,
                &draft.proxy_username,
                SharedString::new_static("proxyuser"),
                ui_state,
                invalid_field,
                theme,
                motion,
                sink,
            ))
            .child(render_secret_field(
                view.msg(SshKey::EditorFieldProxyPassword),
                HostDraftField::ProxyPassword,
                &draft.proxy_password,
                draft.proxy_password_visible,
                view.msg(
                    if has_saved_proxy_password && !draft.clear_saved_proxy_password {
                        SshKey::EditorPlaceholderReplaceProxyPw
                    } else {
                        SshKey::EditorPlaceholderProxyPw
                    },
                ),
                has_saved_proxy_password,
                draft.clear_saved_proxy_password,
                vault_label,
                view.msg(SshKey::EditorClearProxyPwBanner),
                SshUiMessage::ToggleHostDraftProxyPasswordVisibility,
                SshUiMessage::ToggleHostDraftClearSavedProxyPassword,
                ui_state,
                invalid_field,
                view,
                motion,
                sink,
            ));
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
            view.msg(SshKey::EditorSectionOpenssh),
            ct,
        ));

    openssh_section = openssh_section
        .child(render_path_field(
            view.msg(SshKey::EditorFieldCertificateFiles),
            HostDraftField::CertificateFiles,
            &draft.certificate_files,
            view.msg(SshKey::EditorPlaceholderCertificateFiles),
            true,
            ui_state,
            invalid_field,
            view,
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
            .label(view.msg(SshKey::EditorForwardAgentToggle))
            .motion(motion)
            .on_toggle(move |window, cx| {
                fwd_agent_sink(
                    ACTIONS.message(SshUiMessage::ToggleHostDraftForwardAgent),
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
            .label(view.msg(SshKey::EditorForwardX11Toggle))
            .motion(motion)
            .on_toggle(move |window, cx| {
                x11_sink(
                    ACTIONS.message(SshUiMessage::ToggleHostDraftForwardX11),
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
                .label(view.msg(SshKey::EditorForwardX11TrustedToggle))
                .motion(motion)
                .on_toggle(move |window, cx| {
                    x11_trusted_sink(
                        ACTIONS.message(SshUiMessage::ToggleHostDraftForwardX11Trusted),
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
            .label(view.msg(SshKey::EditorGssapiAuthToggle))
            .motion(motion)
            .on_toggle(move |window, cx| {
                gssapi_sink(
                    ACTIONS.message(SshUiMessage::ToggleHostDraftGssapiAuth),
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
                .label(view.msg(SshKey::EditorGssapiDelegateToggle))
                .motion(motion)
                .on_toggle(move |window, cx| {
                    gssapi_del_sink(
                        ACTIONS.message(SshUiMessage::ToggleHostDraftGssapiDelegate),
                        window,
                        cx,
                    );
                }),
            ),
        );
    }

    openssh_section = openssh_section
        .child(render_text_field(
            view.msg(SshKey::EditorFieldSetEnv),
            HostDraftField::SetEnv,
            &draft.set_env,
            view.msg(SshKey::EditorPlaceholderSetEnv),
            ui_state,
            invalid_field,
            theme,
            motion,
            sink,
        ))
        .child(render_text_field(
            view.msg(SshKey::EditorFieldSendEnv),
            HostDraftField::SendEnv,
            &draft.send_env,
            view.msg(SshKey::EditorPlaceholderSendEnv),
            ui_state,
            invalid_field,
            theme,
            motion,
            sink,
        ));

    // Per-host Legacy compatibility toggle card (weak crypto opt-in for older network devices)
    {
        let legacy_on = draft.legacy_compatibility;
        let legacy_sink = Rc::clone(sink);
        let density = view.density();
        let (_, warn_fg, _) = ct.tone_colors(Tone::Warning);
        let mut toggle_row = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(ui_rem(6.0))
            .child(
                Checkbox::new(
                    "ssh-host-legacy-compat-toggle",
                    legacy_on,
                    IconName::Check,
                    ct,
                )
                .label(view.msg(SshKey::EditorLegacyCompatToggle))
                .motion(motion)
                .on_toggle(move |window, cx| {
                    legacy_sink(
                        ACTIONS.message(SshUiMessage::ToggleHostDraftLegacyCompatibility),
                        window,
                        cx,
                    );
                }),
            );
        if legacy_on {
            toggle_row = toggle_row.child(render_legacy_compat_badge(view));
        }

        let legacy_card = Card::new(ct)
            .tone(if legacy_on {
                Tone::Warning
            } else {
                Tone::Neutral
            })
            .padding(density.card_pad.clamp(8.0, 12.0))
            .motion(motion)
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(ui_rem(4.0))
                    .child(toggle_row)
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .pl(ui_rem(24.0))
                            .text_size(ui_rem(10.5))
                            .text_color(if legacy_on { warn_fg } else { theme.text_muted })
                            .child(view.msg(SshKey::EditorLegacyCompatDesc)),
                    ),
            );
        openssh_section = openssh_section.child(legacy_card);
    }

    // Environment Isolation Tag section (Feature 15)
    let mut env_section = div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(SectionHeader::new(
            view.msg(SshKey::EditorSectionEnvironment),
            ct,
        ))
        .child(render_env_selector(draft.env_choice, view, motion, sink));

    if draft.env_choice != HostEnvironmentChoice::None {
        if draft.env_choice == HostEnvironmentChoice::Custom {
            env_section = env_section.child(render_text_field(
                view.msg(SshKey::EditorFieldEnvLabel),
                HostDraftField::EnvCustomLabel,
                &draft.env_custom_label,
                view.msg(SshKey::EditorPlaceholderEnvLabel),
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
                    view.msg(SshKey::EditorFieldEnvColor),
                    HostDraftField::EnvCustomColor,
                    &draft.env_custom_color,
                    view.msg(SshKey::EditorPlaceholderEnvColor),
                    ui_state,
                    invalid_field,
                    theme,
                    motion,
                    sink,
                )))
                .child(div().flex_1().min_w(px(0.0)).child(render_text_field(
                    view.msg(SshKey::EditorFieldEnvWatermark),
                    HostDraftField::EnvWatermark,
                    &draft.env_watermark,
                    view.msg(SshKey::EditorPlaceholderEnvWatermark),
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
            view.msg(SshKey::EditorLabelTag),
            theme,
            motion,
            sink,
        ))
        .child(
            Chip::new(
                "ssh-host-editor-favorite",
                view.msg(SshKey::EditorFavorite),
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
                    ACTIONS.message(SshUiMessage::ToggleHostDraftFavorite),
                    window,
                    cx,
                );
            }),
        );

    let mut body = div()
        .id("ssh-host-editor-body")
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(ui_rem(12.0))
        .child(render_text_field(
            view.msg(SshKey::EditorFieldName),
            HostDraftField::Name,
            &draft.name,
            view.msg(SshKey::EditorPlaceholderName),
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
                    view.msg(SshKey::EditorFieldHostname),
                    HostDraftField::Hostname,
                    &draft.hostname,
                    view.msg(SshKey::EditorPlaceholderHostname),
                    ui_state,
                    invalid_field,
                    theme,
                    motion,
                    sink,
                )))
                .child(
                    div()
                        .w(ui_rem(104.0))
                        .flex_shrink_0()
                        .child(render_text_field(
                            view.msg(SshKey::EditorFieldPort),
                            HostDraftField::Port,
                            &draft.port,
                            SharedString::new_static("22"),
                            ui_state,
                            invalid_field,
                            theme,
                            motion,
                            sink,
                        )),
                ),
        )
        .child(
            div()
                .w_full()
                .flex()
                .flex_row()
                .items_end()
                .gap(px(10.0))
                .child(div().flex_1().min_w(px(0.0)).child(render_text_field(
                    view.msg(SshKey::EditorFieldUsername),
                    HostDraftField::Username,
                    &draft.username,
                    SharedString::new_static("ubuntu"),
                    ui_state,
                    invalid_field,
                    theme,
                    motion,
                    sink,
                )))
                .child(
                    div()
                        .w(ui_rem(156.0))
                        .flex_shrink_0()
                        .child(render_text_field(
                            view.msg(SshKey::EditorFieldGroup),
                            HostDraftField::Group,
                            &draft.group,
                            view.msg(SshKey::EditorPlaceholderGroup),
                            ui_state,
                            invalid_field,
                            theme,
                            motion,
                            sink,
                        )),
                ),
        )
        .child(Divider::horizontal(ct))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(SectionHeader::new(view.msg(SshKey::EditorSectionAuth), ct))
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
        .child(crate::totp_ui::render_host_totp_section(
            ui_state,
            vault_label,
            has_saved_totp_secret,
            invalid_field,
            view,
            sink,
        ))
        .child(Divider::horizontal(ct))
        .child(env_section)
        .child(Divider::horizontal(ct))
        .child(crate::host_appearance::render_ssh_host_appearance_section(
            ui_state, view, sink,
        ))
        .child(tag_fav_row);

    if sync_enabled {
        let preview_alias = pawsh_ssh::derive_ssh_config_alias(&draft.name, &draft.hostname);
        let file_label = draft
            .ssh_config_file
            .as_deref()
            .or(default_ssh_config_path)
            .and_then(|p| p.file_name().and_then(|n| n.to_str()))
            .unwrap_or("config");
        let sync_desc = view.fmt(SshKey::sync_ssh_config_desc(
            preview_alias.as_str(),
            file_label,
        ));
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
                            .label(view.msg(SshKey::EditorSyncSshConfigTitle))
                            .motion(motion)
                            .on_toggle(move |window, cx| {
                                sync_sink(
                                    ACTIONS.message(SshUiMessage::ToggleHostDraftSyncSshConfig),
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
                            .text_size(ui_rem(10.5))
                            .text_color(theme.text_muted)
                            .child(sync_desc),
                    ),
            );
        body = body.child(sync_card);
    }

    let remote_integ_section =
        render_remote_shell_integration_section(draft.remote_shell_integration, view, motion, sink);

    body = body
        .child(Divider::horizontal(ct))
        .child(remote_integ_section)
        .child(render_text_field(
            view.msg(SshKey::EditorFieldStartupCmd),
            HostDraftField::StartupCommand,
            &draft.startup_command,
            view.msg(SshKey::EditorPlaceholderStartupCmd),
            ui_state,
            invalid_field,
            theme,
            motion,
            sink,
        ));

    // Footer
    let mut footer = div()
        .w_full()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(8.0));
    if let Some(edit_id) = draft.editing_profile_id.clone() {
        let del_sink = Rc::clone(sink);
        footer = footer.justify_between().child(
            Button::new("ssh-host-editor-delete", view.msg(SshKey::EditorDelete), ct)
                .variant(ButtonVariant::DangerOutline)
                .size(ControlSize::Sm)
                .icon(IconName::Trash)
                .motion(motion)
                .on_click(move |window, cx| {
                    del_sink(
                        ACTIONS.message(SshUiMessage::DeleteProfile(edit_id.clone())),
                        window,
                        cx,
                    );
                }),
        );
    } else {
        footer = footer.justify_end();
    }
    footer = footer.child(
        div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .justify_end()
            .gap(ui_rem(8.0))
            .child(
                Button::new("ssh-host-editor-cancel", view.msg(SshKey::EditorCancel), ct)
                    .variant(ButtonVariant::Secondary)
                    .size(ControlSize::Sm)
                    .motion(motion)
                    .on_click(move |window, cx| {
                        cancel_sink(ACTIONS.message(SshUiMessage::CancelHostEditor), window, cx);
                    }),
            )
            .child(
                Button::new(
                    "ssh-host-editor-save",
                    if is_editing {
                        view.msg(SshKey::EditorSaveChanges)
                    } else {
                        view.msg(SshKey::EditorSaveHost)
                    },
                    ct,
                )
                .variant(ButtonVariant::Primary)
                .size(ControlSize::Sm)
                .motion(motion)
                .on_click(move |window, cx| {
                    save_sink(ACTIONS.message(SshUiMessage::SubmitHostEditor), window, cx);
                }),
            ),
    );

    let title = if is_editing {
        view.msg(SshKey::EditorTitleEdit)
    } else {
        view.msg(SshKey::EditorTitleNew)
    };

    let exiting = view
        .active_overlay
        .is_none_or(|id| id.as_str() != crate::OVERLAY_HOST_EDITOR);

    let mut modal = Modal::new("ssh-host-editor-card-enter", ct)
        .width(card_w)
        .max_width(560.0)
        .max_height(modal_max_h)
        .scrollable(true)
        .icon(IconName::Server)
        .title(title)
        .close_icon(IconName::Close)
        .close_tooltip(view.msg(SshKey::TooltipClose))
        .motion(motion)
        .footer(footer)
        .child(body);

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
            dismiss_sink(ACTIONS.message(SshUiMessage::CancelHostEditor), window, cx);
        });
    }

    let mut wrapper = div().id("ssh-host-editor-scrim").absolute().inset_0();
    if !exiting {
        wrapper = wrapper
            .occlude()
            .cursor_default()
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation());
    }
    wrapper
        .child(modal.interactive(!exiting))
        .into_any_element()
}

#[allow(
    clippy::too_many_arguments,
    reason = "host editor text field renderer accepts label, field, value, placeholder, UI state, validation state, theme, motion, and sink"
)]
fn render_text_field(
    label: impl Into<SharedString>,
    field: HostDraftField,
    value: &str,
    placeholder: impl Into<SharedString>,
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

    let input = TextInput::new(("ssh-host-field", field as usize), value.to_string(), ct)
        .selection(sel_anchor, sel_cursor)
        .placeholder(placeholder.into())
        .focused(is_focused)
        .invalid(is_invalid)
        .size(ControlSize::Md)
        .motion(motion)
        .on_focus(move |window, cx| {
            focus_sink(
                ACTIONS.message(SshUiMessage::FocusInput(Some(focus))),
                window,
                cx,
            );
        })
        .on_selection_change(move |anchor, cursor, window, cx| {
            sel_sink(
                ACTIONS.message(SshUiMessage::SetInputSelection {
                    focus,
                    anchor,
                    cursor,
                }),
                window,
                cx,
            );
        });

    labeled_input(label, input, ct).into_any_element()
}

#[allow(
    clippy::too_many_arguments,
    reason = "host editor path field renderer accepts label, field, value, placeholder, multi-file flag, UI state, validation state, view, motion, and sink"
)]
fn render_path_field(
    label: impl Into<SharedString>,
    field: HostDraftField,
    value: &str,
    placeholder: impl Into<SharedString>,
    multiple_files: bool,
    ui_state: &SshUiState,
    invalid_field: Option<HostDraftField>,
    view: &WorkspaceRenderView<'_>,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let focus = SshInputFocus::HostDraft(field);
    let is_focused = ui_state.focused_input == Some(focus);
    let is_invalid = invalid_field == Some(field);
    let (sel_anchor, sel_cursor) = ui_state.input_selection(focus);
    let focus_sink = Rc::clone(sink);
    let sel_sink = Rc::clone(sink);
    let browse_sink = Rc::clone(sink);

    let input = TextInput::new(("ssh-host-field", field as usize), value.to_string(), ct)
        .selection(sel_anchor, sel_cursor)
        .placeholder(placeholder.into())
        .focused(is_focused)
        .invalid(is_invalid)
        .size(ControlSize::Md)
        .motion(motion)
        .on_focus(move |window, cx| {
            focus_sink(
                ACTIONS.message(SshUiMessage::FocusInput(Some(focus))),
                window,
                cx,
            );
        })
        .on_selection_change(move |anchor, cursor, window, cx| {
            sel_sink(
                ACTIONS.message(SshUiMessage::SetInputSelection {
                    focus,
                    anchor,
                    cursor,
                }),
                window,
                cx,
            );
        });

    let id_prefix = format!("ssh-host-path-{}", field as usize);
    let row = if multiple_files {
        browse_multiple_files_input_row(
            id_prefix,
            input,
            None,
            view.i18n,
            ct,
            move |chosen, window, cx| {
                browse_sink(
                    ACTIONS.message(SshUiMessage::SetHostDraftField {
                        field,
                        value: chosen,
                    }),
                    window,
                    cx,
                );
            },
        )
    } else {
        browse_file_input_row(
            id_prefix,
            input,
            None,
            view.i18n,
            ct,
            move |chosen, window, cx| {
                browse_sink(
                    ACTIONS.message(SshUiMessage::SetHostDraftField {
                        field,
                        value: chosen,
                    }),
                    window,
                    cx,
                );
            },
        )
    }
    .size(ControlSize::Md)
    .motion(motion);

    FormField::new(label, ct).child(row).into_any_element()
}

#[allow(
    clippy::too_many_arguments,
    reason = "host editor secret field renderer accepts label, field, visibility, vault hints, toggle messages, UI state, validation state, view, motion, and sink"
)]
fn render_secret_field(
    label: impl Into<SharedString>,
    field: HostDraftField,
    value: &str,
    visible: bool,
    placeholder: impl Into<SharedString>,
    has_saved_credential: bool,
    clear_saved: bool,
    vault_label: &str,
    clear_banner_text: impl Into<SharedString>,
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

    let secret_input = SecretInput::new(
        ("ssh-host-field", field as usize),
        value.to_string(),
        visible,
        IconName::Eye,
        IconName::EyeOff,
        ct,
    )
    .selection(sel_anchor, sel_cursor)
    .placeholder(placeholder.into())
    .focused(is_focused)
    .invalid(is_invalid)
    .size(ControlSize::Md)
    .reveal_tooltips(
        view.msg(SshKey::TooltipShowSecret),
        view.msg(SshKey::TooltipHideSecret),
    )
    .motion(motion)
    .on_focus(move |window, cx| {
        focus_sink(
            ACTIONS.message(SshUiMessage::FocusInput(Some(focus))),
            window,
            cx,
        );
    })
    .on_selection_change(move |anchor, cursor, window, cx| {
        sel_sink(
            ACTIONS.message(SshUiMessage::SetInputSelection {
                focus,
                anchor,
                cursor,
            }),
            window,
            cx,
        );
    })
    .on_toggle_reveal(move |window, cx| {
        toggle_vis_sink(ACTIONS.message(toggle_vis_msg.clone()), window, cx);
    });

    let field_el = FormField::new(label, ct).child(secret_input);
    if !(has_saved_credential && value.is_empty()) {
        return field_el.into_any_element();
    }

    let clear_sink = Rc::clone(sink);
    let saved_note: AnyElement = if clear_saved {
        Banner::new(
            ("ssh-host-secret-undo", field as usize),
            clear_banner_text.into(),
            ct,
        )
        .tone(Tone::Warning)
        .motion(motion)
        .action(view.msg(SshKey::EditorUndo), move |window, cx| {
            clear_sink(ACTIONS.message(toggle_clear_msg.clone()), window, cx);
        })
        .into_any_element()
    } else {
        div()
            .id(("ssh-host-secret-clr", field as usize))
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(ui_rem(8.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(ui_rem(11.0))
                    .text_color(theme.text_muted)
                    .truncate()
                    .child(view.fmt(SshKey::saved_in_vault(vault_label))),
            )
            .child(
                Button::new(
                    ("ssh-host-secret-clear-btn", field as usize),
                    view.msg(SshKey::EditorClear),
                    ct,
                )
                .variant(ButtonVariant::Ghost)
                .size(ControlSize::Xs)
                .motion(motion)
                .on_click(move |window, cx| {
                    clear_sink(ACTIONS.message(toggle_clear_msg.clone()), window, cx);
                }),
            )
            .into_any_element()
    };

    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(ui_rem(ct.metrics.form_field_gap))
        .child(field_el)
        .child(saved_note)
        .into_any_element()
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
        SegmentedItem::new(view.msg(SshKey::EditorAuthPrivateKey)).icon(IconName::Key),
        SegmentedItem::new(view.msg(SshKey::EditorAuthAgent)).icon(IconName::ShieldCheck),
        SegmentedItem::new(view.msg(SshKey::EditorAuthPassword)).icon(IconName::Lock),
        SegmentedItem::new(view.msg(SshKey::EditorAuthHardwareKey)).icon(IconName::Fingerprint),
    ];
    let act_sink = Rc::clone(sink);

    SegmentedControl::new("ssh-host-auth-seg", items, active_idx, ct)
        .size(ControlSize::Xs)
        .motion(motion)
        .on_change(move |idx, window, cx| {
            if let Some(&choice) = choices.get(idx) {
                act_sink(
                    ACTIONS.message(SshUiMessage::SetHostDraftAuth(choice)),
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
        (HostAgentChoice::Auto, SshKey::EditorAgentAuto),
        (HostAgentChoice::System, SshKey::EditorAgentSystem),
        (HostAgentChoice::OnePassword, SshKey::EditorAgentOnePassword),
        (HostAgentChoice::CustomPath, SshKey::EditorAgentCustom),
        (HostAgentChoice::Disabled, SshKey::EditorAgentDisabled),
    ];

    let mut chips = div().w_full().flex().flex_wrap().gap(ui_rem(5.0));
    for (idx, (choice, label_key)) in choices.into_iter().enumerate() {
        let act_sink = Rc::clone(sink);
        chips = chips.child(
            Chip::new(("ssh-host-agent-seg", idx), view.msg(label_key), ct)
                .active(current == choice)
                .bordered(true)
                .size(ControlSize::Xs)
                .motion(motion)
                .on_click(move |window, cx| {
                    act_sink(
                        ACTIONS.message(SshUiMessage::SetHostDraftAgent(choice)),
                        window,
                        cx,
                    );
                }),
        );
    }
    chips.into_any_element()
}

fn render_remote_shell_integration_section(
    current: RemoteShellIntegrationMode,
    view: &WorkspaceRenderView<'_>,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme;
    let ct = &theme.components;
    let items = vec![
        SegmentedItem::new(view.msg(SshKey::EditorRemoteShellOff)),
        SegmentedItem::new(view.msg(SshKey::EditorRemoteShellInjectMemory)),
        SegmentedItem::new(view.msg(SshKey::EditorRemoteShellInstallRemote)),
    ];
    let act_sink = Rc::clone(sink);
    let selector = SegmentedControl::new(
        "ssh-host-remote-shell-integ-seg",
        items,
        current.to_index(),
        ct,
    )
    .size(ControlSize::Sm)
    .motion(motion)
    .on_change(move |idx, window, cx| {
        act_sink(
            ACTIONS.message(SshUiMessage::SetHostDraftRemoteShellIntegration(
                RemoteShellIntegrationMode::from_index(idx),
            )),
            window,
            cx,
        );
    });

    let desc_key = match current {
        RemoteShellIntegrationMode::Off => SshKey::EditorRemoteShellDescOff,
        RemoteShellIntegrationMode::InjectMemory => SshKey::EditorRemoteShellDescInjectMemory,
        RemoteShellIntegrationMode::InstallRemote => SshKey::EditorRemoteShellDescInstallRemote,
    };

    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(ui_rem(6.0))
        .child(SectionHeader::new(
            view.msg(SshKey::EditorSectionRemoteShell),
            ct,
        ))
        .child(selector)
        .child(
            div()
                .w_full()
                .min_w_0()
                .text_size(ui_rem(10.5))
                .text_color(theme.text_muted)
                .child(view.msg(desc_key)),
        )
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
        SegmentedItem::new(view.msg(SshKey::EditorProxyNone)),
        SegmentedItem::new(view.msg(SshKey::EditorProxyHttp)),
        SegmentedItem::new(view.msg(SshKey::EditorProxySocks5)),
    ];
    let act_sink = Rc::clone(sink);

    SegmentedControl::new("ssh-host-proxy-seg", items, active_idx, ct)
        .size(ControlSize::Sm)
        .motion(motion)
        .on_change(move |idx, window, cx| {
            if let Some(&choice) = choices.get(idx) {
                act_sink(
                    ACTIONS.message(SshUiMessage::SetHostDraftProxy(choice)),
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
            view.msg(SshKey::EditorEnvNone),
            theme.text_muted,
        ),
        (
            HostEnvironmentChoice::Production,
            view.msg(SshKey::EditorEnvProd),
            theme.danger,
        ),
        (
            HostEnvironmentChoice::Staging,
            view.msg(SshKey::EditorEnvStaging),
            theme.warning,
        ),
        (
            HostEnvironmentChoice::Development,
            view.msg(SshKey::EditorEnvDev),
            theme.success,
        ),
        (
            HostEnvironmentChoice::Testing,
            view.msg(SshKey::EditorEnvTesting),
            theme.accent,
        ),
        (
            HostEnvironmentChoice::Sandbox,
            view.msg(SshKey::EditorEnvSandbox),
            rgb_to_hsla(theme.palette.ansi.magenta, 1.0),
        ),
        (
            HostEnvironmentChoice::Custom,
            view.msg(SshKey::EditorEnvCustom),
            theme.text,
        ),
    ];

    let mut row = div().flex().flex_row().flex_wrap().gap(px(4.0));
    for (choice, label, dot_color) in options {
        let active = current == choice;
        let act_sink = Rc::clone(sink);
        row = row.child(
            SwatchPill::new(("ssh-host-env", choice as usize), dot_color, active, ct)
                .label(label)
                .motion(motion)
                .on_click(move |window, cx| {
                    act_sink(
                        ACTIONS.message(SshUiMessage::SetHostDraftEnvironment(choice)),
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
    label: impl Into<SharedString>,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &theme.components;
    let swatches: [(Option<&'static str>, gpui_kit::Hsla); 6] = [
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
                .text_size(ui_rem(11.0))
                .text_color(theme.text_muted)
                .child(label.into()),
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
                        ACTIONS.message(SshUiMessage::SetHostDraftColorTag(owned_tag.clone())),
                        window,
                        cx,
                    );
                }),
        );
    }

    row.into_any_element()
}

#[cfg(test)]
mod gpui_tests {
    use super::*;
    use crate::plugin::SshSharedState;
    use crate::ui_plugin::SshUiPlugin;
    use crate::{CMD_NEW_HOST, OVERLAY_NEW_CONNECTION_MENU, PLUGIN_ID};
    use gpui_kit::{
        AppContext as _, Context, Modifiers, MouseDownEvent, MouseUpEvent, Render, ScrollDelta,
        ScrollEvent, ScrollSource, TestAppContext, Window, point, size,
    };
    use parking_lot::RwLock;
    use pawsh_core::{
        I18nRegistry, I18nSnapshot, Locale, PluginId, SurfaceStyle, TabId, ThemePalette, ThemeTone,
        WindowId,
    };
    use pawsh_plugin_api::{CommandId, CommandRegistry, HostAction, OverlayId, ServiceRegistry};
    use pawsh_ui::motion::{MotionTokens, PrepaintMotionElement, PresenceSlot};
    use pawsh_ui::{UiPlugin, host_action_sink};
    use std::cell::RefCell;
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    struct HostEditorHarness {
        shared: Arc<RwLock<SshSharedState>>,
        ui: SshUiPlugin,
        theme: Arc<ResolvedTheme>,
        terminal_settings: pawsh_ui::TerminalSettings,
        motion: MotionPolicy,
        i18n: Arc<I18nSnapshot>,
        commands: CommandRegistry,
        services: ServiceRegistry,
        active_overlay: Option<OverlayId>,
        active_popover: Option<OverlayId>,
        overlay_slot: PresenceSlot<OverlayId>,
        popover_slot: PresenceSlot<OverlayId>,
        pending_actions: Rc<RefCell<Vec<HostAction>>>,
        renders: usize,
    }

    impl HostEditorHarness {
        fn new(
            ssh_config_path: PathBuf,
            theme: ResolvedTheme,
            motion: MotionPolicy,
            locale: Locale,
        ) -> Self {
            let reg = I18nRegistry::with_core_bundles(locale);
            reg.register_bundles(&PluginId::from(PLUGIN_ID), crate::i18n::BUNDLES);
            let i18n = reg.snapshot();
            let shared = Arc::new(RwLock::new(SshSharedState {
                ssh_config_path_override: Some(ssh_config_path),
                sidebar_open: true,
                ..Default::default()
            }));
            let ui = SshUiPlugin::new(Arc::clone(&shared));
            Self {
                shared,
                ui,
                theme: Arc::new(theme),
                terminal_settings: pawsh_ui::TerminalSettings::default(),
                motion,
                i18n,
                commands: CommandRegistry::new(),
                services: ServiceRegistry::new(),
                active_overlay: None,
                active_popover: None,
                overlay_slot: PresenceSlot::new(&motion),
                popover_slot: PresenceSlot::new(&motion),
                pending_actions: Rc::new(RefCell::new(Vec::new())),
                renders: 0,
            }
        }

        fn process_actions(
            &mut self,
            initial: Vec<HostAction>,
            window: &mut Window,
            cx: &mut Context<Self>,
        ) {
            let mut queue = std::collections::VecDeque::from(initial);
            let mut steps = 0;
            while let Some(action) = queue.pop_front() {
                steps += 1;
                assert!(steps < 64, "action dispatch loop overflow");
                match action {
                    HostAction::OpenOverlay(id) => {
                        self.active_popover = None;
                        let now = cx.background_executor().now();
                        self.popover_slot.set_target(None, now, &self.motion);
                        self.active_overlay = Some(id.clone());
                        self.overlay_slot.set_target(Some(id), now, &self.motion);
                        cx.notify();
                    }
                    HostAction::CloseOverlay => {
                        self.active_overlay = None;
                        let now = cx.background_executor().now();
                        self.overlay_slot.set_target(None, now, &self.motion);
                        cx.notify();
                    }
                    HostAction::TogglePopover(id) => {
                        let now = cx.background_executor().now();
                        if self.active_popover.as_ref() == Some(&id) {
                            self.active_popover = None;
                            self.popover_slot.set_target(None, now, &self.motion);
                        } else {
                            self.active_overlay = None;
                            self.overlay_slot.set_target(None, now, &self.motion);
                            self.active_popover = Some(id.clone());
                            self.popover_slot.set_target(Some(id), now, &self.motion);
                        }
                        cx.notify();
                    }
                    HostAction::ClosePopover => {
                        self.active_popover = None;
                        let now = cx.background_executor().now();
                        self.popover_slot.set_target(None, now, &self.motion);
                        cx.notify();
                    }
                    HostAction::PluginMessage { payload, .. } => {
                        let emitted = self.ui.handle_message(payload, window, cx);
                        queue.extend(emitted);
                        cx.notify();
                    }
                    HostAction::InvokeCommand(cmd_id) => {
                        let emitted = {
                            let view = WorkspaceRenderView {
                                window_id: WindowId::new(),
                                theme: &self.theme,
                                motion: &self.motion,
                                i18n: &self.i18n,
                                system_tone: ThemeTone::Dark,
                                system_accent: None,
                                terminal_settings: &self.terminal_settings,
                                active_sessions_display: pawsh_ui::ActiveSessionsDisplay::default(),
                                chrome_layout: pawsh_ui::ChromeLayoutState::default(),
                                tabs: &[],
                                active_tab: TabId::new(),
                                active_pane: None,
                                active_session: None,
                                active_cursor: None,
                                active_env_style: None,
                                all_sessions: &[],
                                zoomed_pane: None,
                                font_zoom_percent: None,
                                window_focused: true,
                                viewport_size: window.viewport_size(),
                                active_overlay: self.active_overlay.as_ref(),
                                active_popover: self.active_popover.as_ref(),
                                settings_open: false,
                                active_settings_tab: None,
                                active_settings_sub_section: None,
                                settings_highlight_anchor: None,
                                mcp_server_enabled: false,
                                reduce_motion: false,
                                commands: &self.commands,
                                quick_connect: &[],
                                plugin_descriptors: &[],
                                services: &self.services,
                            };
                            self.ui.handle_command(&cmd_id, &view, window, cx)
                        };
                        queue.extend(emitted);
                        cx.notify();
                    }
                    HostAction::SavePluginConfig { config, .. } => {
                        let parsed = crate::plugin::SshPluginConfig::from_toml_value(Some(&config));
                        self.shared.write().apply_config(parsed);
                    }
                    HostAction::NotifyPluginUi => {
                        cx.notify();
                    }
                    _ => {}
                }
            }
        }

        fn drain_pending(&mut self, window: &mut Window, cx: &mut Context<Self>) {
            let actions = std::mem::take(&mut *self.pending_actions.borrow_mut());
            if !actions.is_empty() {
                self.process_actions(actions, window, cx);
            }
        }
    }

    impl Render for HostEditorHarness {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            self.renders += 1;
            let overlay_progress = self.overlay_slot.tick_with_cx(window, cx, &self.motion);
            let popover_progress = self.popover_slot.tick_with_cx(window, cx, &self.motion);
            let entity = cx.entity();
            let pending = Rc::clone(&self.pending_actions);
            let sink = host_action_sink(move |action, window, cx| {
                pending.borrow_mut().push(action);
                entity.update(cx, |this, cx| {
                    this.drain_pending(window, cx);
                });
            });

            let view = WorkspaceRenderView {
                window_id: WindowId::new(),
                theme: &self.theme,
                motion: &self.motion,
                i18n: &self.i18n,
                system_tone: if self.theme.palette.is_light {
                    ThemeTone::Light
                } else {
                    ThemeTone::Dark
                },
                system_accent: None,
                terminal_settings: &self.terminal_settings,
                active_sessions_display: pawsh_ui::ActiveSessionsDisplay::default(),
                chrome_layout: pawsh_ui::ChromeLayoutState::default(),
                tabs: &[],
                active_tab: TabId::new(),
                active_pane: None,
                active_session: None,
                active_cursor: None,
                active_env_style: None,
                all_sessions: &[],
                zoomed_pane: None,
                font_zoom_percent: None,
                window_focused: true,
                viewport_size: window.viewport_size(),
                active_overlay: self.active_overlay.as_ref(),
                active_popover: self.active_popover.as_ref(),
                settings_open: false,
                active_settings_tab: None,
                active_settings_sub_section: None,
                settings_highlight_anchor: None,
                mcp_server_enabled: false,
                reduce_motion: false,
                commands: &self.commands,
                quick_connect: &[],
                plugin_descriptors: &[],
                services: &self.services,
            };

            let sidebar = self.ui.render_sidebar(&view, window, &sink);
            let popover_exiting = self.popover_slot.is_exiting();
            let popover_el = self.popover_slot.rendered().and_then(|id| {
                self.ui.render_overlay(id, &view, &sink).map(|el| {
                    if popover_exiting {
                        let p = popover_progress.clamp(0.0, 1.0);
                        let exit_dy = MotionTokens::DEFAULT.slide_sm * (1.0 - p);
                        PrepaintMotionElement::new(
                            div().absolute().inset_0().opacity(p).child(el),
                            point(px(0.0), px(exit_dy)),
                            false,
                        )
                        .into_any_element()
                    } else {
                        el
                    }
                })
            });

            let overlay_exiting = self.overlay_slot.is_exiting();
            let overlay_el = self.overlay_slot.rendered().and_then(|id| {
                self.ui.render_overlay(id, &view, &sink).map(|el| {
                    if overlay_exiting {
                        let p = overlay_progress.clamp(0.0, 1.0);
                        let exit_dy = MotionTokens::DEFAULT.slide_sm * (1.0 - p);
                        PrepaintMotionElement::new(
                            div().absolute().inset_0().opacity(p).child(el),
                            point(px(0.0), px(exit_dy)),
                            false,
                        )
                        .into_any_element()
                    } else {
                        el
                    }
                })
            });

            let mut root = div().size_full().relative().flex().flex_row();
            if let Some(sb) = sidebar {
                root = root.child(sb.element);
            }
            root = root.child(div().flex_1().h_full());
            if let Some(pop) = popover_el {
                let mut layer = div()
                    .id("pawsh-popover-layer")
                    .absolute()
                    .inset_0()
                    .child(pop);
                if !popover_exiting {
                    layer = layer.occlude().cursor_default();
                }
                root = root.child(layer);
            }
            if let Some(modal) = overlay_el {
                let mut layer = div()
                    .id("pawsh-overlay-layer")
                    .absolute()
                    .inset_0()
                    .child(modal);
                if !overlay_exiting {
                    layer = layer.occlude().cursor_default();
                }
                root = root.child(layer);
            }
            root
        }
    }

    fn unique_ssh_cfg_path(tag: &str) -> (PathBuf, PathBuf) {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "pawsh-ssh-host-editor-{tag}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let cfg = dir.join("config");
        (dir, cfg)
    }

    #[gpui_kit::test]
    fn host_editor_modal_interactive_lifecycle_never_panics(cx: &mut TestAppContext) {
        let (dir, ssh_cfg) = unique_ssh_cfg_path("lifecycle");
        let configs: Vec<(&str, ResolvedTheme, MotionPolicy, Locale, (f32, f32))> = vec![
            (
                "ultra-dark-acrylic-zh",
                ResolvedTheme::resolve(
                    &ThemePalette::core_default(),
                    &SurfaceStyle::acrylic_default(),
                ),
                MotionPolicy::ultra(),
                Locale::ZhCn,
                (1200.0, 760.0),
            ),
            (
                "balanced-light-opaque-en",
                ResolvedTheme::resolve(
                    &ThemePalette::core_light_default(),
                    &SurfaceStyle::core_opaque(),
                ),
                MotionPolicy::balanced(),
                Locale::En,
                (640.0, 480.0),
            ),
        ];

        for (label, theme, motion, locale, (w, h)) in configs {
            cx.update(|cx| {
                gpui_kit::init(cx);
                cx.set_global(motion);
            });
            let (win, visual_cx) = cx.add_window_view({
                let ssh_cfg = ssh_cfg.clone();
                move |window, cx| {
                    let harness =
                        cx.new(|_| HostEditorHarness::new(ssh_cfg, theme, motion, locale));
                    gpui_kit::base::Root::new(harness, window, cx)
                }
            });
            let harness = win.read_with(visual_cx, |root, _| {
                root.view()
                    .clone()
                    .downcast::<HostEditorHarness>()
                    .expect("HostEditorHarness")
            });
            let win_handle = visual_cx.update(|window, _| window.window_handle());
            visual_cx.simulate_window_resize(win_handle, size(px(w), px(h)));
            visual_cx.update(|window, cx| {
                window.draw(cx).clear(cx);
            });
            visual_cx.run_until_parked();

            // 1. Open New Connection Menu popover, then immediately trigger CMD_NEW_HOST
            //    (so popover exits while host editor modal enters simultaneously).
            visual_cx.update(|window, cx| {
                harness.update(cx, |h, cx| {
                    h.process_actions(
                        vec![HostAction::TogglePopover(OverlayId::new(
                            OVERLAY_NEW_CONNECTION_MENU,
                        ))],
                        window,
                        cx,
                    );
                });
                window.draw(cx).clear(cx);
            });
            visual_cx.update(|window, cx| {
                harness.update(cx, |h, cx| {
                    h.process_actions(
                        vec![
                            HostAction::ClosePopover,
                            HostAction::InvokeCommand(CommandId::new(CMD_NEW_HOST)),
                        ],
                        window,
                        cx,
                    );
                });
                window.draw(cx).clear(cx);
            });

            // 2. Sweep mouse across modal, trigger tooltip hover delay, scroll modal body!
            for step in 0..18 {
                let pt = point(px(w * 0.5), px(80.0 + (step as f32) * 28.0));
                visual_cx.simulate_mouse_move(pt, None, Modifiers::default());
                visual_cx.update(|window, cx| {
                    window.draw(cx).clear(cx);
                });
                visual_cx
                    .executor()
                    .advance_clock(Duration::from_millis(16));
                visual_cx.run_until_parked();
            }

            // Simulate scroll wheel inside the modal body
            for dy in [-3.0_f32, -3.0, -3.0, 2.0] {
                visual_cx.simulate_event(ScrollEvent {
                    position: point(px(w * 0.5), px(h * 0.5)),
                    delta: ScrollDelta::Lines(point(0.0, dy)),
                    modifiers: Modifiers::default(),
                    touch_phase: gpui_kit::TouchPhase::Moved,
                    source: ScrollSource::default(),
                });
                visual_cx
                    .executor()
                    .advance_clock(Duration::from_millis(16));
                visual_cx.update(|window, cx| {
                    window.draw(cx).clear(cx);
                });
                visual_cx.run_until_parked();
            }

            // 3. Interactive click sweep over the modal card (inputs, segments, checkboxes,
            //    swatches, chips, and buttons).
            let card_w = (w - 40.0).clamp(320.0, 560.0);
            let card_left = (w - card_w).max(20.0) * 0.5;
            for row in 0..10 {
                for col in 0..4 {
                    visual_cx.update(|window, cx| {
                        let open = harness.read(cx).active_overlay.is_some();
                        if !open {
                            harness.update(cx, |h, cx| {
                                h.process_actions(
                                    vec![HostAction::InvokeCommand(CommandId::new(CMD_NEW_HOST))],
                                    window,
                                    cx,
                                );
                            });
                            window.draw(cx).clear(cx);
                        }
                    });
                    let pt = point(
                        px(card_left + 20.0 + (card_w - 40.0) * (col as f32 / 3.0)),
                        px(44.0 + (h - 88.0) * (row as f32 / 9.0)),
                    );
                    visual_cx.simulate_mouse_move(pt, None, Modifiers::default());
                    visual_cx.simulate_event(MouseDownEvent {
                        position: pt,
                        modifiers: Modifiers::default(),
                        button: MouseButton::Left,
                        click_count: 1,
                        first_mouse: false,
                    });
                    visual_cx.simulate_event(MouseUpEvent {
                        position: pt,
                        modifiers: Modifiers::default(),
                        button: MouseButton::Left,
                        click_count: 1,
                    });
                    visual_cx
                        .executor()
                        .advance_clock(Duration::from_millis(16));
                    visual_cx.update(|window, cx| {
                        window.draw(cx).clear(cx);
                    });
                    visual_cx.run_until_parked();
                }
            }

            // 3b. Test double-click, triple-click, drag-select, and UI scaling 1.25x.
            let scale = 1.25_f32;
            visual_cx.update(|window, cx| {
                pawsh_ui::UiScale::new(scale).apply_to_window(window);
                harness.update(cx, |h, cx| {
                    h.process_actions(
                        vec![HostAction::InvokeCommand(CommandId::new(CMD_NEW_HOST))],
                        window,
                        cx,
                    );
                    let draft = &mut h.ui.ui_state_mut_for_test().host_draft;
                    draft.name = "生产环境-服务器-01".to_string();
                    draft.hostname = "prod.example.com".to_string();
                    draft.username = "deploy".to_string();
                    draft.auth = HostAuthChoice::Password;
                    draft.secret_input = "密码🔐12345!".to_string();
                });
                window.draw(cx).clear(cx);
            });
            for click_count in [1usize, 2, 3] {
                let pt = point(px(w * 0.5), px(h * 0.30));
                visual_cx.simulate_mouse_move(pt, None, Modifiers::default());
                visual_cx.simulate_event(MouseDownEvent {
                    position: pt,
                    modifiers: Modifiers::default(),
                    button: MouseButton::Left,
                    click_count,
                    first_mouse: false,
                });
                visual_cx.simulate_mouse_move(
                    point(px(w * 0.5 + 80.0), px(h * 0.30)),
                    Some(MouseButton::Left),
                    Modifiers::default(),
                );
                visual_cx.simulate_event(MouseUpEvent {
                    position: point(px(w * 0.5 + 80.0), px(h * 0.30)),
                    modifiers: Modifiers::default(),
                    button: MouseButton::Left,
                    click_count,
                });
                visual_cx.update(|window, cx| {
                    window.draw(cx).clear(cx);
                });
                visual_cx.run_until_parked();
            }

            // Allow ModalEnter prepaint slide animation to settle before hit-testing Save Host.
            visual_cx
                .executor()
                .advance_clock(Duration::from_millis(400));
            visual_cx.update(|window, cx| {
                window.draw(cx).clear(cx);
            });
            visual_cx.run_until_parked();

            // 3c. Directly click the Save Host button (inside bottom-right footer of scaled modal)
            //     without hitting the outer backdrop scrim (which would dismiss the modal).
            let card = visual_cx
                .debug_bounds("pawsh-modal-card")
                .expect("host editor modal card debug bounds");
            let save_pt = point(
                card.origin.x + card.size.width - px(40.0 * scale),
                card.origin.y + card.size.height - px(26.0 * scale),
            );
            visual_cx.simulate_mouse_move(save_pt, None, Modifiers::default());
            visual_cx.simulate_event(MouseDownEvent {
                position: save_pt,
                modifiers: Modifiers::default(),
                button: MouseButton::Left,
                click_count: 1,
                first_mouse: false,
            });
            visual_cx.simulate_event(MouseUpEvent {
                position: save_pt,
                modifiers: Modifiers::default(),
                button: MouseButton::Left,
                click_count: 1,
            });
            visual_cx
                .executor()
                .advance_clock(Duration::from_millis(16));
            visual_cx.update(|window, cx| {
                window.draw(cx).clear(cx);
            });
            visual_cx.run_until_parked();
            let (overlay_open, saved_len, val_err) = harness.read_with(visual_cx, |h, _| {
                (
                    h.active_overlay.is_some(),
                    h.shared.read().saved_profiles.len(),
                    h.ui.ui_state().host_draft.validation_error.clone(),
                )
            });
            assert!(
                !overlay_open && saved_len > 0,
                "expected mouse click on Save Host button at {save_pt:?} (card={card:?}, {label}) to submit and close modal; overlay_open={overlay_open}, saved_len={saved_len}, val_err={val_err:?}"
            );
            visual_cx.update(|window, _| {
                pawsh_ui::UiScale::default().apply_to_window(window);
            });

            // 4. Reopen cleanly, toggle all modes + checkboxes, trigger validation error, then submit valid host!
            visual_cx.update(|window, cx| {
                harness.update(cx, |h, cx| {
                    h.process_actions(
                        vec![HostAction::InvokeCommand(CommandId::new(CMD_NEW_HOST))],
                        window,
                        cx,
                    );
                });
                window.draw(cx).clear(cx);
            });

            let toggle_msgs = vec![
                SshUiMessage::SetHostDraftAuth(HostAuthChoice::PrivateKey),
                SshUiMessage::SetHostDraftAuth(HostAuthChoice::Password),
                SshUiMessage::SetHostDraftAuth(HostAuthChoice::HardwareKey),
                SshUiMessage::ToggleHostDraftHardwareResident,
                SshUiMessage::SetHostDraftAgent(HostAgentChoice::CustomPath),
                SshUiMessage::SetHostDraftProxy(HostProxyChoice::Socks5),
                SshUiMessage::SetHostDraftEnvironment(HostEnvironmentChoice::Custom),
                SshUiMessage::ToggleHostDraftForwardAgent,
                SshUiMessage::ToggleHostDraftForwardX11,
                SshUiMessage::ToggleHostDraftForwardX11Trusted,
                SshUiMessage::ToggleHostDraftGssapiAuth,
                SshUiMessage::ToggleHostDraftGssapiDelegate,
                SshUiMessage::ToggleHostDraftLegacyCompatibility,
                SshUiMessage::SetHostDraftRemoteShellIntegration(
                    RemoteShellIntegrationMode::InjectMemory,
                ),
                SshUiMessage::SetHostDraftRemoteShellIntegration(
                    RemoteShellIntegrationMode::InstallRemote,
                ),
                SshUiMessage::ToggleHostDraftFavorite,
                SshUiMessage::SubmitHostEditor, // triggers validation error banner
            ];
            for msg in toggle_msgs {
                visual_cx.update(|window, cx| {
                    harness.update(cx, |h, cx| {
                        h.process_actions(
                            vec![HostAction::plugin_message(PLUGIN_ID, msg)],
                            window,
                            cx,
                        );
                    });
                    window.draw(cx).clear(cx);
                });
                visual_cx
                    .executor()
                    .advance_clock(Duration::from_millis(16));
                visual_cx.run_until_parked();
            }

            // Fill valid PrivateKey + CustomPath agent with non-ASCII Windows paths and a
            // non-ASCII custom environment color (6-byte UTF-8 "红色") and submit!
            visual_cx.update(|window, cx| {
                harness.update(cx, |h, cx| {
                    h.process_actions(
                        vec![HostAction::InvokeCommand(CommandId::new(CMD_NEW_HOST))],
                        window,
                        cx,
                    );
                    let draft = &mut h.ui.ui_state_mut_for_test().host_draft;
                    draft.name = "测试服务器".to_string();
                    draft.hostname = "10.0.0.88".to_string();
                    draft.username = "deploy".to_string();
                    draft.auth = HostAuthChoice::PrivateKey;
                    draft.identity_file = r"D:\工作\密钥\id_ed25519".to_string();
                    draft.agent_choice = HostAgentChoice::CustomPath;
                    draft.custom_agent_path = r"D:\工具\代理\agent.sock".to_string();
                    draft.env_choice = HostEnvironmentChoice::Production;
                    draft.env_custom_color = "红色".to_string();
                    draft.appearance.expanded = true;
                    draft.appearance.theme = Some("pawsh-core-light".to_string());
                    draft.appearance.font_family.set_text("Fira Code");
                    draft.appearance.font_size_tenths = Some(150);
                    draft.appearance.cursor_shape = Some(pawsh_core::CursorShape::Beam);
                    draft.appearance.opacity_pct = Some(86);
                    draft.sync_with_ssh_config = true;
                    cx.notify();
                });
                window.draw(cx).clear(cx);
                harness.update(cx, |h, cx| {
                    h.process_actions(
                        vec![HostAction::plugin_message(
                            PLUGIN_ID,
                            SshUiMessage::SubmitHostEditor,
                        )],
                        window,
                        cx,
                    );
                });
                window.draw(cx).clear(cx);
            });

            // 5. Animate modal exit frames while hovering over the newly created host in the sidebar!
            for step in 0..24 {
                visual_cx
                    .executor()
                    .advance_clock(Duration::from_millis(16));
                let pt = point(px(120.0), px(90.0 + (step as f32) * 14.0));
                visual_cx.simulate_mouse_move(pt, None, Modifiers::default());
                visual_cx.update(|window, cx| {
                    window.draw(cx).clear(cx);
                });
                visual_cx.run_until_parked();
            }

            // Verify saved host exists, persisted appearance overrides, and rendered cleanly
            let (saved_count, saved_appearance) = harness.read_with(visual_cx, |h, _| {
                let profiles = &h.shared.read().saved_profiles;
                (
                    profiles.len(),
                    profiles
                        .iter()
                        .find(|p| p.name == "测试服务器")
                        .and_then(|p| p.appearance.clone()),
                )
            });
            assert!(saved_count >= 1);
            let app_ov = saved_appearance.expect("saved host should persist appearance overrides");
            assert_eq!(app_ov.theme.as_deref(), Some("pawsh-core-light"));
            assert_eq!(app_ov.font_family.as_deref(), Some("Fira Code"));
            assert_eq!(app_ov.font_size, Some(15.0));
            assert_eq!(app_ov.cursor_shape, Some(pawsh_core::CursorShape::Beam));
            assert_eq!(app_ov.opacity, Some(0.86));
            let renders = harness.read_with(visual_cx, |h, _| h.renders);
            assert!(renders > 30, "expected many rendered frames, got {renders}");
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[gpui_kit::test]
    fn legacy_compatibility_toggle_badges_banner_and_hot_disable(cx: &mut TestAppContext) {
        use pawsh_core::{ConnectionState, SessionId, TerminalSize};
        use pawsh_plugin_api::{HostEvent, StatusAlign, TerminalBarDock};
        use pawsh_ssh::{SshProfile, StrictHostKeyChecking};
        use pawsh_ui::{SessionSummary, TabSummary};

        let (dir, ssh_cfg) = unique_ssh_cfg_path("legacy-badge");
        let theme =
            ResolvedTheme::resolve(&ThemePalette::core_default(), &SurfaceStyle::core_opaque());
        let motion = MotionPolicy::instant();

        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(motion);
        });

        let (win, visual_cx) = cx.add_window_view(move |window, cx| {
            let harness = cx.new(|_| HostEditorHarness::new(ssh_cfg, theme, motion, Locale::En));
            gpui_kit::base::Root::new(harness, window, cx)
        });
        let harness = win.read_with(visual_cx, |root, _| {
            root.view()
                .clone()
                .downcast::<HostEditorHarness>()
                .expect("HostEditorHarness")
        });

        visual_cx.update(|window, cx| {
            harness.update(cx, |h, cx| {
                h.shared.write().active = true;

                // Seed a host with OpenSSH directives + legacy_compatibility=false, edit it,
                // toggle Legacy compatibility ON, save, and verify lossless preservation!
                let mut existing = SshProfile::new("cisco-core", "192.168.10.1", "admin");
                existing.strict_host_key_checking = StrictHostKeyChecking::AcceptNew;
                existing.host_key_alias = Some("core-sw-alias".to_string());
                existing.ciphers = Some("+aes128-cbc".to_string());
                existing.forward_x11_timeout = Some(600);
                let existing_arc = Arc::new(existing);

                h.process_actions(
                    vec![
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            SshUiMessage::OpenEditHostModal(existing_arc),
                        ),
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            SshUiMessage::ToggleHostDraftLegacyCompatibility,
                        ),
                        HostAction::plugin_message(PLUGIN_ID, SshUiMessage::SubmitHostEditor),
                    ],
                    window,
                    cx,
                );
            });
            window.draw(cx).clear(cx);
        });

        let saved_profile = harness.read_with(visual_cx, |h, _| {
            h.shared
                .read()
                .saved_profiles
                .iter()
                .find(|p| p.name == "cisco-core")
                .cloned()
                .expect("saved legacy host profile")
        });
        assert!(saved_profile.legacy_compatibility);
        assert_eq!(
            saved_profile.strict_host_key_checking,
            StrictHostKeyChecking::AcceptNew
        );
        assert_eq!(
            saved_profile.host_key_alias.as_deref(),
            Some("core-sw-alias")
        );
        assert_eq!(saved_profile.ciphers.as_deref(), Some("+aes128-cbc"));
        assert_eq!(saved_profile.forward_x11_timeout, Some(600));

        // Verify tab badge, status badge, and terminal-top legacy banner are emitted when active,
        // NOT emitted for non-legacy sessions, and disappear cleanly on hot-disable!
        let legacy_sid = SessionId::new();
        let modern_sid = SessionId::new();
        let legacy_target = saved_profile.to_session_target();
        let modern_target = SshProfile::new("modern-srv", "10.0.0.5", "ops").to_session_target();

        visual_cx.update(|window, cx| {
            harness.update(cx, |h, cx| {
                let _ = h.ui.handle_event(
                    &HostEvent::SessionOpened {
                        session_id: legacy_sid,
                        target: legacy_target.clone(),
                    },
                    window,
                    cx,
                );
                let _ = h.ui.handle_event(
                    &HostEvent::SessionOpened {
                        session_id: modern_sid,
                        target: modern_target.clone(),
                    },
                    window,
                    cx,
                );

                let sink = host_action_sink(|_, _, _| {});
                let legacy_tab = TabSummary {
                    id: TabId::new(),
                    title: "cisco-core".into(),
                    transport_id: "ssh".into(),
                    icon_path: None,
                    color_tag: None,
                    connection_state: ConnectionState::Connected,
                    pane_count: 1,
                    is_active: true,
                    focused_session_id: Some(legacy_sid),
                    has_custom_title: false,
                    is_plugin_view: false,
                    running_command: None,
                };
                let modern_tab = TabSummary {
                    id: TabId::new(),
                    title: "modern-srv".into(),
                    transport_id: "ssh".into(),
                    icon_path: None,
                    color_tag: None,
                    connection_state: ConnectionState::Connected,
                    pane_count: 1,
                    is_active: false,
                    focused_session_id: Some(modern_sid),
                    has_custom_title: false,
                    is_plugin_view: false,
                    running_command: None,
                };
                let active_legacy = SessionSummary {
                    id: legacy_sid,
                    target: legacy_target.clone(),
                    title: "cisco-core".into(),
                    detail_text: None,
                    connection_state: ConnectionState::Connected,
                    size: TerminalSize::new(80, 24),
                };

                let view_active = WorkspaceRenderView {
                    window_id: WindowId::new(),
                    theme: &h.theme,
                    motion: &h.motion,
                    i18n: &h.i18n,
                    system_tone: ThemeTone::Dark,
                    system_accent: None,
                    terminal_settings: &h.terminal_settings,
                    active_sessions_display: pawsh_ui::ActiveSessionsDisplay::default(),
                    chrome_layout: pawsh_ui::ChromeLayoutState::default(),
                    tabs: &[legacy_tab.clone(), modern_tab.clone()],
                    active_tab: legacy_tab.id,
                    active_pane: None,
                    active_session: Some(&active_legacy),
                    active_cursor: None,
                    active_env_style: None,
                    all_sessions: &[],
                    zoomed_pane: None,
                    font_zoom_percent: None,
                    window_focused: true,
                    viewport_size: window.viewport_size(),
                    active_overlay: None,
                    active_popover: None,
                    settings_open: false,
                    active_settings_tab: None,
                    active_settings_sub_section: None,
                    settings_highlight_anchor: None,
                    mcp_server_enabled: false,
                    reduce_motion: false,
                    commands: &h.commands,
                    quick_connect: &[],
                    plugin_descriptors: &[],
                    services: &h.services,
                };

                assert!(h.ui.render_tab_badge(&legacy_tab, &view_active).is_some());
                assert!(h.ui.render_tab_badge(&modern_tab, &view_active).is_none());
                assert!(
                    !h.ui
                        .render_terminal_bar(TerminalBarDock::Top, &view_active, &sink)
                        .is_empty()
                );
                assert!(
                    !h.ui
                        .render_status_segments(StatusAlign::Left, &view_active, &sink)
                        .is_empty()
                );

                // Hot-disable clears tracked sessions and suppresses all badges & banners!
                h.shared.write().active = false;
                let _ = h.ui.on_deactivate(window, cx);
                assert!(h.ui.ui_state().legacy_sessions.is_empty());
                assert!(h.ui.render_tab_badge(&legacy_tab, &view_active).is_none());
                assert!(
                    h.ui.render_terminal_bar(TerminalBarDock::Top, &view_active, &sink)
                        .is_empty()
                );
                assert!(
                    h.ui.render_status_segments(StatusAlign::Left, &view_active, &sink)
                        .is_empty()
                );
            });
        });

        let _ = std::fs::remove_dir_all(&dir);
    }
}
