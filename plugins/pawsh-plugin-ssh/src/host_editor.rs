//! Centered 480px macOS-style frosted Add / Edit SSH Host Z5 modal sheet
//! (`OverlayId("pawsh.ssh.host_editor")`) supporting comprehensive auth (Private Key, SSH Agent,
//! Password, YubiKey/FIDO2 Hardware Key), Agent Preference (Auto / System / 1Password / Custom /
//! Disabled), multi-hop `ProxyJump`, HTTP CONNECT / SOCKS5 proxy routing with vault-backed proxy
//! passwords, and Visual Environment Isolation tags (`Prod` / `Staging` / `Dev` / `Test` / `Sandbox` / `Custom`).

use crate::PLUGIN_ID;
use crate::state::{
    HostAgentChoice, HostAuthChoice, HostDraftField, HostEnvironmentChoice, HostProxyChoice,
    SshInputFocus, SshUiMessage, SshUiState,
};
use gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    StatefulInteractiveElement, Styled, div, px, rgba,
};
use pawsh_plugin_api::HostAction;
use pawsh_ui::{
    GlassTokens, HostActionSink, ICON_INLINE, ICON_SECTION, ICON_SM, ICON_TOOLBAR, IconName,
    ResolvedTheme, WorkspaceRenderView, render_icon, rgb_to_hsla,
};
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
    let glass = GlassTokens::from_theme(theme);
    let draft = &ui_state.host_draft;
    let is_editing = draft.editing_profile_id.is_some() || draft.original_ssh_alias.is_some();

    let vw = f32::from(view.viewport_size.width);
    let vh = f32::from(view.viewport_size.height);
    let card_w = if vw.is_finite() && vw > 0.0 {
        (vw - 32.0).clamp(320.0, 480.0)
    } else {
        480.0
    };
    let body_max_h = if vh.is_finite() && vh > 0.0 {
        (vh - 150.0).clamp(180.0, 520.0)
    } else {
        520.0
    };

    let dismiss_sink = Rc::clone(sink);
    let close_sink = Rc::clone(sink);
    let cancel_sink = Rc::clone(sink);
    let save_sink = Rc::clone(sink);
    let hover_bg = glass.control_hover_bg;

    let accent_btn_fg = if theme.palette.colors.accent.is_light() {
        rgb_to_hsla(theme.palette.colors.bg, 1.0)
    } else {
        rgba(0xFFFFFFFF).into()
    };

    // Header (50px)
    let header = div()
        .h(px(50.0))
        .w_full()
        .flex_shrink_0()
        .px(px(18.0))
        .border_b_1()
        .border_color(glass.divider)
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
                .gap(px(9.0))
                .child(render_icon(IconName::Server, ICON_SECTION, theme.accent).flex_shrink_0())
                .child(
                    div()
                        .min_w_0()
                        .text_size(px(15.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text)
                        .truncate()
                        .child(if is_editing {
                            view.t("ssh.editor.title_edit").into_owned()
                        } else {
                            view.t("ssh.editor.title_new").into_owned()
                        }),
                ),
        )
        .child(
            div()
                .id("ssh-host-editor-close")
                .w(px(26.0))
                .h(px(26.0))
                .flex_shrink_0()
                .rounded(px(6.0))
                .cursor_pointer()
                .flex()
                .items_center()
                .justify_center()
                .hover(move |s| s.bg(hover_bg))
                .on_click(move |_ev, window, cx| {
                    close_sink(
                        HostAction::plugin_message(PLUGIN_ID, SshUiMessage::CancelHostEditor),
                        window,
                        cx,
                    );
                })
                .child(render_icon(IconName::Close, ICON_TOOLBAR, theme.text_muted)),
        );

    let auth_selector = render_auth_segmented(draft.auth, view, &glass, sink);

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
                ui_state.focused_input,
                theme,
                &glass,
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
                ui_state.focused_input,
                view,
                &glass,
                sink,
            ))
            .into_any_element(),
        HostAuthChoice::Agent => div()
            .px(px(10.0))
            .py(px(8.0))
            .rounded(px(7.0))
            .bg(glass.control_bg)
            .text_size(px(11.5))
            .text_color(theme.text_muted)
            .child(view.t("ssh.editor.agent_info").into_owned())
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
            ui_state.focused_input,
            view,
            &glass,
            sink,
        ),
        HostAuthChoice::HardwareKey => {
            let res_sink = Rc::clone(sink);
            let checked = draft.hardware_key_resident;
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(render_text_field(
                    &view.t("ssh.editor.field_sk_path"),
                    HostDraftField::IdentityFile,
                    &draft.identity_file,
                    &view.t("ssh.editor.placeholder_sk_path"),
                    ui_state.focused_input,
                    theme,
                    &glass,
                    sink,
                ))
                .child(
                    div()
                        .id("ssh-host-sk-resident-toggle")
                        .cursor_pointer()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .py(px(2.0))
                        .on_click(move |_ev, window, cx| {
                            res_sink(
                                HostAction::plugin_message(
                                    PLUGIN_ID,
                                    SshUiMessage::ToggleHostDraftHardwareResident,
                                ),
                                window,
                                cx,
                            );
                        })
                        .child(
                            div()
                                .w(px(15.0))
                                .h(px(15.0))
                                .flex_shrink_0()
                                .rounded(px(4.0))
                                .bg(if checked {
                                    theme.accent
                                } else {
                                    glass.control_bg
                                })
                                .border_1()
                                .border_color(if checked {
                                    theme.accent
                                } else {
                                    glass.subtle_border
                                })
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(if checked {
                                    render_icon(IconName::Check, 11.0, accent_btn_fg)
                                        .into_any_element()
                                } else {
                                    div().into_any_element()
                                }),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(11.5))
                                .text_color(theme.text)
                                .child(view.t("ssh.editor.sk_resident_toggle").into_owned()),
                        ),
                )
                .child(
                    div()
                        .px(px(10.0))
                        .py(px(7.0))
                        .rounded(px(7.0))
                        .bg(glass.control_bg)
                        .text_size(px(11.0))
                        .text_color(theme.text_muted)
                        .child(view.t("ssh.editor.sk_info").into_owned()),
                )
                .into_any_element()
        }
    };

    // SSH Agent Preference section
    let mut agent_section = div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(
            div()
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text_muted)
                .child(view.t("ssh.editor.section_agent").into_owned()),
        )
        .child(render_agent_selector(draft.agent_choice, view, &glass, sink));
    if draft.agent_choice == HostAgentChoice::CustomPath {
        agent_section = agent_section.child(render_text_field(
            &view.t("ssh.editor.field_custom_agent"),
            HostDraftField::CustomAgentPath,
            &draft.custom_agent_path,
            &view.t("ssh.editor.placeholder_custom_agent"),
            ui_state.focused_input,
            theme,
            &glass,
            sink,
        ));
    }

    // ProxyJump + Proxy Routing section
    let mut routing_section = div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(
            div()
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text_muted)
                .child(view.t("ssh.editor.section_routing").into_owned()),
        )
        .child(render_text_field(
            &view.t("ssh.editor.field_jump_host"),
            HostDraftField::JumpHost,
            &draft.jump_host,
            &view.t("ssh.editor.placeholder_jump_host"),
            ui_state.focused_input,
            theme,
            &glass,
            sink,
        ))
        .child(render_proxy_selector(draft.proxy_choice, view, &glass, sink));

    if draft.proxy_choice != HostProxyChoice::None {
        let default_port_ph = if draft.proxy_choice == HostProxyChoice::HttpConnect {
            "8080"
        } else {
            "1080"
        };
        routing_section = routing_section
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(10.0))
                    .child(div().flex_1().min_w(px(0.0)).child(render_text_field(
                        &view.t("ssh.editor.field_proxy_host"),
                        HostDraftField::ProxyHost,
                        &draft.proxy_host,
                        &view.t("ssh.editor.placeholder_proxy_host"),
                        ui_state.focused_input,
                        theme,
                        &glass,
                        sink,
                    )))
                    .child(div().w(px(82.0)).flex_shrink_0().child(render_text_field(
                        &view.t("ssh.editor.field_proxy_port"),
                        HostDraftField::ProxyPort,
                        &draft.proxy_port,
                        default_port_ph,
                        ui_state.focused_input,
                        theme,
                        &glass,
                        sink,
                    ))),
            )
            .child(render_text_field(
                &view.t("ssh.editor.field_proxy_user"),
                HostDraftField::ProxyUsername,
                &draft.proxy_username,
                "proxyuser",
                ui_state.focused_input,
                theme,
                &glass,
                sink,
            ))
            .child(render_secret_field(
                &view.t("ssh.editor.field_proxy_password"),
                HostDraftField::ProxyPassword,
                &draft.proxy_password,
                draft.proxy_password_visible,
                &view.t(if has_saved_proxy_password && !draft.clear_saved_proxy_password {
                    "ssh.editor.placeholder_replace_proxy_pw"
                } else {
                    "ssh.editor.placeholder_proxy_pw"
                }),
                has_saved_proxy_password,
                draft.clear_saved_proxy_password,
                vault_label,
                &view.t_args("ssh.editor.hint_password", &[("vault", vault_label)]),
                &view.t("ssh.editor.clear_proxy_pw_banner"),
                SshUiMessage::ToggleHostDraftProxyPasswordVisibility,
                SshUiMessage::ToggleHostDraftClearSavedProxyPassword,
                ui_state.focused_input,
                view,
                &glass,
                sink,
            ));
    }

    // Environment Isolation Tag section (Feature 15)
    let mut env_section = div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(
            div()
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text_muted)
                .child(view.t("ssh.editor.section_environment").into_owned()),
        )
        .child(render_env_selector(draft.env_choice, view, &glass, sink));

    if draft.env_choice != HostEnvironmentChoice::None {
        if draft.env_choice == HostEnvironmentChoice::Custom {
            env_section = env_section.child(render_text_field(
                &view.t("ssh.editor.field_env_label"),
                HostDraftField::EnvCustomLabel,
                &draft.env_custom_label,
                &view.t("ssh.editor.placeholder_env_label"),
                ui_state.focused_input,
                theme,
                &glass,
                sink,
            ));
        }
        env_section = env_section.child(
            div()
                .flex()
                .flex_row()
                .gap(px(10.0))
                .child(div().flex_1().min_w(px(0.0)).child(render_text_field(
                    &view.t("ssh.editor.field_env_color"),
                    HostDraftField::EnvCustomColor,
                    &draft.env_custom_color,
                    &view.t("ssh.editor.placeholder_env_color"),
                    ui_state.focused_input,
                    theme,
                    &glass,
                    sink,
                )))
                .child(div().flex_1().min_w(px(0.0)).child(render_text_field(
                    &view.t("ssh.editor.field_env_watermark"),
                    HostDraftField::EnvWatermark,
                    &draft.env_watermark,
                    &view.t("ssh.editor.placeholder_env_watermark"),
                    ui_state.focused_input,
                    theme,
                    &glass,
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
            &glass,
            sink,
        ))
        .child(
            div()
                .id("ssh-host-editor-favorite")
                .flex_shrink_0()
                .h(px(28.0))
                .px(px(10.0))
                .rounded(px(7.0))
                .whitespace_nowrap()
                .cursor_pointer()
                .bg(if draft.favorite {
                    glass.warning_tint
                } else {
                    glass.control_bg
                })
                .border_1()
                .border_color(if draft.favorite {
                    glass.warning_border
                } else {
                    glass.subtle_border
                })
                .flex()
                .flex_row()
                .items_center()
                .gap(px(5.0))
                .text_size(px(12.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if draft.favorite {
                    theme.warning
                } else {
                    theme.text_muted
                })
                .hover(move |s| s.bg(hover_bg))
                .on_click(move |_ev, window, cx| {
                    fav_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            SshUiMessage::ToggleHostDraftFavorite,
                        ),
                        window,
                        cx,
                    );
                })
                .child(
                    render_icon(
                        IconName::Star,
                        ICON_SM,
                        if draft.favorite {
                            theme.warning
                        } else {
                            theme.text_muted
                        },
                    )
                    .flex_shrink_0(),
                )
                .child(view.t("ssh.editor.favorite").into_owned()),
        );

    let mut body = div()
        .id("ssh-host-editor-body")
        .p(px(18.0))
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
            ui_state.focused_input,
            theme,
            &glass,
            sink,
        ))
        .child(
            div()
                .flex()
                .flex_row()
                .gap(px(10.0))
                .child(div().flex_1().min_w(px(0.0)).child(render_text_field(
                    &view.t("ssh.editor.field_hostname"),
                    HostDraftField::Hostname,
                    &draft.hostname,
                    &view.t("ssh.editor.placeholder_hostname"),
                    ui_state.focused_input,
                    theme,
                    &glass,
                    sink,
                )))
                .child(div().w(px(82.0)).flex_shrink_0().child(render_text_field(
                    &view.t("ssh.editor.field_port"),
                    HostDraftField::Port,
                    &draft.port,
                    "22",
                    ui_state.focused_input,
                    theme,
                    &glass,
                    sink,
                ))),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .gap(px(10.0))
                .child(div().flex_1().min_w(px(0.0)).child(render_text_field(
                    &view.t("ssh.editor.field_username"),
                    HostDraftField::Username,
                    &draft.username,
                    "ubuntu",
                    ui_state.focused_input,
                    theme,
                    &glass,
                    sink,
                )))
                .child(
                    div()
                        .w(px(148.0))
                        .flex_shrink_0()
                        .child(render_text_field(
                            &view.t("ssh.editor.field_group"),
                            HostDraftField::Group,
                            &draft.group,
                            &view.t("ssh.editor.placeholder_group"),
                            ui_state.focused_input,
                            theme,
                            &glass,
                            sink,
                        )),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(
                    div()
                        .text_size(px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text_muted)
                        .child(view.t("ssh.editor.section_auth").into_owned()),
                )
                .child(auth_selector)
                .child(auth_detail),
        )
        .child(agent_section)
        .child(routing_section)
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
        let row_bg = if sync_on {
            glass.control_active_bg
        } else {
            glass.control_bg
        };
        let row_border = if sync_on {
            theme.accent
        } else {
            glass.subtle_border
        };
        let check_fg = if sync_on {
            theme.accent
        } else {
            theme.text_muted
        };
        let sync_row = div()
            .id("ssh-host-editor-sync-toggle")
            .w_full()
            .px(px(10.0))
            .py(px(8.0))
            .rounded(px(8.0))
            .cursor_pointer()
            .bg(row_bg)
            .border_1()
            .border_color(row_border)
            .flex()
            .flex_row()
            .items_center()
            .gap(px(9.0))
            .hover(move |s| s.bg(hover_bg))
            .on_click(move |_ev, window, cx| {
                sync_sink(
                    HostAction::plugin_message(
                        PLUGIN_ID,
                        SshUiMessage::ToggleHostDraftSyncSshConfig,
                    ),
                    window,
                    cx,
                );
            })
            .child(
                div()
                    .w(px(16.0))
                    .h(px(16.0))
                    .flex_shrink_0()
                    .rounded(px(4.0))
                    .border_1()
                    .border_color(check_fg)
                    .bg(if sync_on {
                        theme.accent
                    } else {
                        rgba(0x00000000).into()
                    })
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(if sync_on {
                        render_icon(IconName::Check, ICON_SM, accent_btn_fg).into_any_element()
                    } else {
                        div().into_any_element()
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .flex()
                    .flex_col()
                    .gap(px(1.0))
                    .child(
                        div()
                            .text_size(px(12.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.text)
                            .child(view.t("ssh.editor.sync_ssh_config_title").into_owned()),
                    )
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(theme.text_muted)
                            .truncate()
                            .child(sync_desc),
                    ),
            );
        body = body.child(sync_row);
    }

    body = body.child(render_text_field(
            &view.t("ssh.editor.field_startup_cmd"),
            HostDraftField::StartupCommand,
            &draft.startup_command,
            &view.t("ssh.editor.placeholder_startup_cmd"),
            ui_state.focused_input,
            theme,
            &glass,
            sink,
        ));

    if let Some(err) = &draft.validation_error {
        body = body.child(
            div()
                .px(px(10.0))
                .py(px(8.0))
                .rounded(px(7.0))
                .bg(glass.danger_tint)
                .border_1()
                .border_color(glass.danger_border)
                .text_size(px(12.0))
                .text_color(theme.danger)
                .child(err.clone()),
        );
    }

    // Footer (52px)
    let left_footer: AnyElement = if let Some(edit_id) = draft.editing_profile_id.clone() {
        let del_sink = Rc::clone(sink);
        let d_bg = glass.danger_tint;
        div()
            .id("ssh-host-editor-delete")
            .flex_shrink_0()
            .h(px(30.0))
            .px(px(10.0))
            .rounded(px(7.0))
            .whitespace_nowrap()
            .cursor_pointer()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(5.0))
            .text_size(px(12.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme.danger)
            .hover(move |s| s.bg(d_bg))
            .on_click(move |_ev, window, cx| {
                del_sink(
                    HostAction::plugin_message(
                        PLUGIN_ID,
                        SshUiMessage::DeleteProfile(edit_id.clone()),
                    ),
                    window,
                    cx,
                );
            })
            .child(render_icon(IconName::Trash, ICON_SM, theme.danger).flex_shrink_0())
            .child(view.t("ssh.editor.delete").into_owned())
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
        .h(px(52.0))
        .w_full()
        .flex_shrink_0()
        .px(px(18.0))
        .border_t_1()
        .border_color(glass.divider)
        .flex()
        .flex_row()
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
                    div()
                        .id("ssh-host-editor-cancel")
                        .flex_shrink_0()
                        .h(px(30.0))
                        .px(px(12.0))
                        .rounded(px(7.0))
                        .whitespace_nowrap()
                        .cursor_pointer()
                        .bg(glass.control_bg)
                        .border_1()
                        .border_color(glass.subtle_border)
                        .flex()
                        .items_center()
                        .text_size(px(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text)
                        .hover(move |s| s.bg(hover_bg))
                        .on_click(move |_ev, window, cx| {
                            cancel_sink(
                                HostAction::plugin_message(
                                    PLUGIN_ID,
                                    SshUiMessage::CancelHostEditor,
                                ),
                                window,
                                cx,
                            );
                        })
                        .child(view.t("ssh.editor.cancel").into_owned()),
                )
                .child(
                    div()
                        .id("ssh-host-editor-save")
                        .flex_shrink_0()
                        .h(px(30.0))
                        .px(px(14.0))
                        .rounded(px(7.0))
                        .whitespace_nowrap()
                        .cursor_pointer()
                        .bg(theme.accent)
                        .flex()
                        .items_center()
                        .text_size(px(12.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(accent_btn_fg)
                        .on_click(move |_ev, window, cx| {
                            save_sink(
                                HostAction::plugin_message(
                                    PLUGIN_ID,
                                    SshUiMessage::SubmitHostEditor,
                                ),
                                window,
                                cx,
                            );
                        })
                        .child(if is_editing {
                            view.t("ssh.editor.save_changes").into_owned()
                        } else {
                            view.t("ssh.editor.save_host").into_owned()
                        }),
                ),
        );

    let card = div()
        .id("ssh-host-editor-card")
        .w(px(card_w))
        .rounded(px(12.0))
        .overflow_hidden()
        .bg(glass.z5_modal)
        .border_1()
        .border_color(glass.subtle_border)
        .shadow(glass.z5_shadow())
        .relative()
        .flex()
        .flex_col()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        .child(
            div()
                .absolute()
                .top_0()
                .left(px(14.0))
                .right(px(14.0))
                .h(px(1.0))
                .bg(glass.specular_top),
        )
        .child(header)
        .child(body)
        .child(footer);

    div()
        .id("ssh-host-editor-scrim")
        .absolute()
        .inset_0()
        .occlude()
        .bg(glass.z5_scrim)
        .flex()
        .items_center()
        .justify_center()
        .on_mouse_down(MouseButton::Left, move |_ev, window, cx| {
            cx.stop_propagation();
            dismiss_sink(
                HostAction::plugin_message(PLUGIN_ID, SshUiMessage::CancelHostEditor),
                window,
                cx,
            );
        })
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        .on_scroll(|_, _, cx| cx.stop_propagation())
        .child(view.motion.wrap_modal_enter(
            "ssh-host-editor-card-enter",
            view.reduce_motion,
            card,
        ))
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_text_field(
    label: &str,
    field: HostDraftField,
    value: &str,
    placeholder: &str,
    focused_input: Option<SshInputFocus>,
    theme: &ResolvedTheme,
    glass: &GlassTokens,
    sink: &HostActionSink,
) -> AnyElement {
    let is_focused = focused_input == Some(SshInputFocus::HostDraft(field));
    let focus_sink = Rc::clone(sink);

    let inner = if value.is_empty() {
        div()
            .flex_1()
            .min_w(px(0.0))
            .overflow_hidden()
            .flex()
            .flex_row()
            .items_center()
            .child(if is_focused {
                div()
                    .w(px(1.5))
                    .h(px(14.0))
                    .mr(px(2.0))
                    .flex_shrink_0()
                    .bg(theme.accent)
                    .into_any_element()
            } else {
                div().into_any_element()
            })
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .text_size(px(12.5))
                    .text_color(theme.text_muted)
                    .truncate()
                    .child(placeholder.to_string()),
            )
    } else {
        div()
            .flex_1()
            .min_w(px(0.0))
            .flex()
            .flex_row()
            .items_center()
            .overflow_hidden()
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .text_size(px(12.5))
                    .text_color(theme.text)
                    .truncate()
                    .child(value.to_string()),
            )
            .child(if is_focused {
                div()
                    .w(px(1.5))
                    .h(px(14.0))
                    .ml(px(1.0))
                    .flex_shrink_0()
                    .bg(theme.accent)
                    .into_any_element()
            } else {
                div().into_any_element()
            })
    };

    div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(
            div()
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if is_focused {
                    theme.accent
                } else {
                    theme.text_muted
                })
                .child(label.to_string()),
        )
        .child(
            div()
                .id(("ssh-host-field", field as usize))
                .h(px(32.0))
                .px(px(10.0))
                .rounded(px(7.0))
                .overflow_hidden()
                .cursor_text()
                .bg(glass.control_bg)
                .border_1()
                .border_color(if is_focused {
                    theme.accent
                } else {
                    glass.subtle_border
                })
                .flex()
                .flex_row()
                .items_center()
                .on_click(move |_ev, window, cx| {
                    focus_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            SshUiMessage::FocusInput(Some(SshInputFocus::HostDraft(field))),
                        ),
                        window,
                        cx,
                    );
                })
                .child(inner),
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
    focused_input: Option<SshInputFocus>,
    view: &WorkspaceRenderView<'_>,
    glass: &GlassTokens,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme;
    let is_focused = focused_input == Some(SshInputFocus::HostDraft(field));
    let focus_sink = Rc::clone(sink);
    let toggle_vis_sink = Rc::clone(sink);
    let hover_bg = glass.control_hover_bg;

    let display_value = if visible {
        value.to_string()
    } else {
        "•".repeat(value.chars().count())
    };

    let inner = if display_value.is_empty() {
        div()
            .flex_1()
            .min_w(px(0.0))
            .overflow_hidden()
            .flex()
            .flex_row()
            .items_center()
            .child(if is_focused {
                div()
                    .w(px(1.5))
                    .h(px(14.0))
                    .mr(px(2.0))
                    .flex_shrink_0()
                    .bg(theme.accent)
                    .into_any_element()
            } else {
                div().into_any_element()
            })
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .text_size(px(12.0))
                    .text_color(theme.text_muted)
                    .truncate()
                    .child(placeholder.to_string()),
            )
    } else {
        div()
            .flex_1()
            .min_w(px(0.0))
            .flex()
            .flex_row()
            .items_center()
            .overflow_hidden()
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .text_size(px(12.5))
                    .text_color(theme.text)
                    .truncate()
                    .child(display_value),
            )
            .child(if is_focused {
                div()
                    .w(px(1.5))
                    .h(px(14.0))
                    .ml(px(1.0))
                    .flex_shrink_0()
                    .bg(theme.accent)
                    .into_any_element()
            } else {
                div().into_any_element()
            })
    };

    let mut container = div()
        .flex()
        .flex_col()
        .gap(px(5.0))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if is_focused {
                            theme.accent
                        } else {
                            theme.text_muted
                        })
                        .child(label.to_string()),
                ),
        )
        .child(
            div()
                .id(("ssh-host-field", field as usize))
                .h(px(32.0))
                .px(px(10.0))
                .rounded(px(7.0))
                .overflow_hidden()
                .cursor_text()
                .bg(glass.control_bg)
                .border_1()
                .border_color(if is_focused {
                    theme.accent
                } else {
                    glass.subtle_border
                })
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .on_click(move |_ev, window, cx| {
                    focus_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            SshUiMessage::FocusInput(Some(SshInputFocus::HostDraft(field))),
                        ),
                        window,
                        cx,
                    );
                })
                .child(inner)
                .child(
                    div()
                        .id(("ssh-host-secret-vis", field as usize))
                        .w(px(22.0))
                        .h(px(22.0))
                        .flex_shrink_0()
                        .rounded(px(4.0))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_center()
                        .hover(move |s| s.bg(hover_bg))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(move |_ev, window, cx| {
                            cx.stop_propagation();
                            toggle_vis_sink(
                                HostAction::plugin_message(PLUGIN_ID, toggle_vis_msg.clone()),
                                window,
                                cx,
                            );
                        })
                        .child(render_icon(
                            if visible {
                                IconName::EyeOff
                            } else {
                                IconName::Eye
                            },
                            ICON_INLINE,
                            theme.text_muted,
                        )),
                ),
        );

    if has_saved_credential && value.is_empty() {
        let clear_sink = Rc::clone(sink);
        if clear_saved {
            container = container.child(
                div()
                    .px(px(8.0))
                    .py(px(5.0))
                    .rounded(px(6.0))
                    .bg(glass.warning_tint)
                    .border_1()
                    .border_color(glass.warning_border)
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(11.0))
                            .text_color(theme.warning)
                            .child(clear_banner_text.to_string()),
                    )
                    .child(
                        div()
                            .id(("ssh-host-secret-undo", field as usize))
                            .flex_shrink_0()
                            .px(px(6.0))
                            .py(px(2.0))
                            .rounded(px(4.0))
                            .whitespace_nowrap()
                            .cursor_pointer()
                            .text_size(px(11.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.text)
                            .hover(move |s| s.bg(hover_bg))
                            .on_click(move |_ev, window, cx| {
                                clear_sink(
                                    HostAction::plugin_message(PLUGIN_ID, toggle_clear_msg.clone()),
                                    window,
                                    cx,
                                );
                            })
                            .child(view.t("ssh.editor.undo").into_owned()),
                    ),
            );
        } else {
            container = container.child(
                div()
                    .px(px(8.0))
                    .py(px(5.0))
                    .rounded(px(6.0))
                    .bg(glass.accent_tint)
                    .border_1()
                    .border_color(glass.subtle_border)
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
                            .gap(px(5.0))
                            .text_size(px(11.0))
                            .text_color(theme.accent)
                            .child(render_icon(IconName::Lock, ICON_SM, theme.accent).flex_shrink_0())
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(view.t_args(
                                        "ssh.editor.saved_in_vault",
                                        &[("vault", vault_label)],
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .id(("ssh-host-secret-clr", field as usize))
                            .flex_shrink_0()
                            .px(px(6.0))
                            .py(px(2.0))
                            .rounded(px(4.0))
                            .whitespace_nowrap()
                            .cursor_pointer()
                            .text_size(px(11.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.danger)
                            .hover(move |s| s.bg(hover_bg))
                            .on_click(move |_ev, window, cx| {
                                clear_sink(
                                    HostAction::plugin_message(PLUGIN_ID, toggle_clear_msg.clone()),
                                    window,
                                    cx,
                                );
                            })
                            .child(view.t("ssh.editor.clear").into_owned()),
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
    glass: &GlassTokens,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme;
    let options = [
        (
            HostAuthChoice::PrivateKey,
            view.t("ssh.editor.auth_private_key").into_owned(),
            IconName::Key,
        ),
        (
            HostAuthChoice::Agent,
            view.t("ssh.editor.auth_agent").into_owned(),
            IconName::Terminal,
        ),
        (
            HostAuthChoice::Password,
            view.t("ssh.editor.auth_password").into_owned(),
            IconName::Lock,
        ),
        (
            HostAuthChoice::HardwareKey,
            view.t("ssh.editor.auth_hardware_key").into_owned(),
            IconName::ShieldAlert,
        ),
    ];

    let mut row = div()
        .p(px(3.0))
        .rounded(px(8.0))
        .bg(glass.control_bg)
        .border_1()
        .border_color(glass.subtle_border)
        .flex()
        .flex_row()
        .gap(px(3.0));

    for (choice, label, icon) in options {
        let active = current == choice;
        let act_sink = Rc::clone(sink);
        let hover_bg = glass.control_hover_bg;
        let fg = if active { theme.text } else { theme.text_muted };
        row = row.child(
            div()
                .id(("ssh-host-auth", choice as usize))
                .flex_1()
                .min_w_0()
                .h(px(27.0))
                .px(px(4.0))
                .rounded(px(6.0))
                .overflow_hidden()
                .whitespace_nowrap()
                .cursor_pointer()
                .bg(if active {
                    glass.control_active_bg
                } else {
                    rgba(0x00000000).into()
                })
                .flex()
                .flex_row()
                .items_center()
                .justify_center()
                .gap(px(4.0))
                .text_size(px(11.5))
                .font_weight(if active {
                    FontWeight::MEDIUM
                } else {
                    FontWeight::NORMAL
                })
                .text_color(fg)
                .hover(move |s| if active { s } else { s.bg(hover_bg) })
                .on_click(move |_ev, window, cx| {
                    act_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            SshUiMessage::SetHostDraftAuth(choice),
                        ),
                        window,
                        cx,
                    );
                })
                .child(
                    render_icon(
                        icon,
                        ICON_SM,
                        if active {
                            theme.accent
                        } else {
                            theme.text_muted
                        },
                    )
                    .flex_shrink_0(),
                )
                .child(div().min_w_0().truncate().child(label)),
        );
    }

    row.into_any_element()
}

fn render_agent_selector(
    current: HostAgentChoice,
    view: &WorkspaceRenderView<'_>,
    glass: &GlassTokens,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme;
    let options = [
        (HostAgentChoice::Auto, view.t("ssh.editor.agent_auto")),
        (HostAgentChoice::System, view.t("ssh.editor.agent_system")),
        (
            HostAgentChoice::OnePassword,
            view.t("ssh.editor.agent_1password"),
        ),
        (
            HostAgentChoice::CustomPath,
            view.t("ssh.editor.agent_custom"),
        ),
        (
            HostAgentChoice::Disabled,
            view.t("ssh.editor.agent_disabled"),
        ),
    ];

    let mut row = div()
        .p(px(3.0))
        .rounded(px(8.0))
        .bg(glass.control_bg)
        .border_1()
        .border_color(glass.subtle_border)
        .flex()
        .flex_row()
        .gap(px(3.0));

    for (choice, label) in options {
        let active = current == choice;
        let act_sink = Rc::clone(sink);
        let hover_bg = glass.control_hover_bg;
        row = row.child(
            div()
                .id(("ssh-host-agent", choice as usize))
                .flex_1()
                .min_w_0()
                .h(px(25.0))
                .px(px(4.0))
                .rounded(px(5.0))
                .overflow_hidden()
                .whitespace_nowrap()
                .cursor_pointer()
                .bg(if active {
                    glass.control_active_bg
                } else {
                    rgba(0x00000000).into()
                })
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(11.0))
                .font_weight(if active {
                    FontWeight::MEDIUM
                } else {
                    FontWeight::NORMAL
                })
                .text_color(if active { theme.text } else { theme.text_muted })
                .hover(move |s| if active { s } else { s.bg(hover_bg) })
                .on_click(move |_ev, window, cx| {
                    act_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            SshUiMessage::SetHostDraftAgent(choice),
                        ),
                        window,
                        cx,
                    );
                })
                .child(div().min_w_0().truncate().child(label.into_owned())),
        );
    }

    row.into_any_element()
}

fn render_proxy_selector(
    current: HostProxyChoice,
    view: &WorkspaceRenderView<'_>,
    glass: &GlassTokens,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme;
    let options = [
        (HostProxyChoice::None, view.t("ssh.editor.proxy_none")),
        (
            HostProxyChoice::HttpConnect,
            view.t("ssh.editor.proxy_http"),
        ),
        (HostProxyChoice::Socks5, view.t("ssh.editor.proxy_socks5")),
    ];

    let mut row = div()
        .p(px(3.0))
        .rounded(px(8.0))
        .bg(glass.control_bg)
        .border_1()
        .border_color(glass.subtle_border)
        .flex()
        .flex_row()
        .gap(px(3.0));

    for (choice, label) in options {
        let active = current == choice;
        let act_sink = Rc::clone(sink);
        let hover_bg = glass.control_hover_bg;
        row = row.child(
            div()
                .id(("ssh-host-proxy", choice as usize))
                .flex_1()
                .min_w_0()
                .h(px(25.0))
                .px(px(4.0))
                .rounded(px(5.0))
                .overflow_hidden()
                .whitespace_nowrap()
                .cursor_pointer()
                .bg(if active {
                    glass.control_active_bg
                } else {
                    rgba(0x00000000).into()
                })
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(11.0))
                .font_weight(if active {
                    FontWeight::MEDIUM
                } else {
                    FontWeight::NORMAL
                })
                .text_color(if active { theme.text } else { theme.text_muted })
                .hover(move |s| if active { s } else { s.bg(hover_bg) })
                .on_click(move |_ev, window, cx| {
                    act_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            SshUiMessage::SetHostDraftProxy(choice),
                        ),
                        window,
                        cx,
                    );
                })
                .child(div().min_w_0().truncate().child(label.into_owned())),
        );
    }

    row.into_any_element()
}

fn render_env_selector(
    current: HostEnvironmentChoice,
    view: &WorkspaceRenderView<'_>,
    glass: &GlassTokens,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme;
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
        let hover_bg = glass.control_hover_bg;
        row = row.child(
            div()
                .id(("ssh-host-env", choice as usize))
                .h(px(24.0))
                .px(px(8.0))
                .rounded(px(6.0))
                .whitespace_nowrap()
                .cursor_pointer()
                .bg(if active {
                    glass.control_active_bg
                } else {
                    glass.control_bg
                })
                .border_1()
                .border_color(if active {
                    dot_color
                } else {
                    glass.subtle_border
                })
                .flex()
                .flex_row()
                .items_center()
                .gap(px(5.0))
                .text_size(px(11.0))
                .font_weight(if active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::NORMAL
                })
                .text_color(if active { theme.text } else { theme.text_muted })
                .hover(move |s| if active { s } else { s.bg(hover_bg) })
                .on_click(move |_ev, window, cx| {
                    act_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            SshUiMessage::SetHostDraftEnvironment(choice),
                        ),
                        window,
                        cx,
                    );
                })
                .child(
                    div()
                        .w(px(6.0))
                        .h(px(6.0))
                        .flex_shrink_0()
                        .rounded_full()
                        .bg(dot_color),
                )
                .child(label.into_owned()),
        );
    }

    row.into_any_element()
}

fn render_color_tag_picker(
    current: Option<&str>,
    label: &str,
    theme: &ResolvedTheme,
    glass: &GlassTokens,
    sink: &HostActionSink,
) -> AnyElement {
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
        .gap(px(6.0))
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
            div()
                .id(("ssh-host-tag", idx))
                .w(px(18.0))
                .h(px(18.0))
                .flex_shrink_0()
                .rounded_full()
                .cursor_pointer()
                .flex()
                .items_center()
                .justify_center()
                .border_1()
                .border_color(if selected {
                    theme.text
                } else {
                    glass.subtle_border
                })
                .on_click(move |_ev, window, cx| {
                    act_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            SshUiMessage::SetHostDraftColorTag(owned_tag.clone()),
                        ),
                        window,
                        cx,
                    );
                })
                .child(div().w(px(10.0)).h(px(10.0)).rounded_full().bg(color)),
        );
    }

    row.into_any_element()
}
