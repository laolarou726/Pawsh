//! Z5 blocking security & authentication sheets for `pawsh-plugin-ssh`:
//!
//! 1. [`render_host_key_modal`]: Unknown SSH Host Fingerprint confirmation & Host Key
//!    Mismatch (MITM) alert (`OverlayId("pawsh.ssh.host_key")`).
//! 2. [`render_auth_modal`]: Interactive SSH Password, Private Key Passphrase, and
//!    Keyboard-Interactive / 2FA challenge sheet (`OverlayId("pawsh.ssh.auth")`).

use crate::PLUGIN_ID;
use crate::state::{HardwareKeyTouchPrompt, SshInputFocus, SshUiMessage, SshUiState};
use gpui::{
    AnyElement, BoxShadow, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    StatefulInteractiveElement, Styled, div, point, px, rgba,
};
use pawsh_plugin_api::HostAction;
use pawsh_ssh::{AuthPrompt, AuthPromptKind, HostKeyDecision, HostKeyPrompt, HostKeyStatus};
use pawsh_ui::{
    GlassTokens, HostActionSink, ICON_INLINE, ICON_SECTION, ICON_SM, IconName, ResolvedTheme,
    WorkspaceRenderView, render_icon, rgb_to_hsla,
};
use std::rc::Rc;

/// Cross-platform monospace font family for fingerprint blocks and server challenge prompts.
#[inline]
const fn platform_mono_font() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        "Menlo"
    }
    #[cfg(target_os = "windows")]
    {
        "Consolas"
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        "Monospace"
    }
}

/// Renders the Z5 Unknown Host Key / Host Key Mismatch security verification modal.
pub fn render_host_key_modal(
    prompt: &HostKeyPrompt,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme;
    let glass = GlassTokens::from_theme(theme);
    let is_mismatch = matches!(prompt.status, HostKeyStatus::Mismatch { .. });
    let session_id = prompt.session_id;
    let request_id = prompt.request_id;
    let host_addr = if prompt.port == 22 {
        prompt.host.clone()
    } else {
        format!("{}:{}", prompt.host, prompt.port)
    };

    let vw = f32::from(view.viewport_size.width);
    let vh = f32::from(view.viewport_size.height);
    let max_card_w = if is_mismatch { 490.0 } else { 460.0 };
    let card_width = if vw.is_finite() && vw > 0.0 {
        px((vw - 32.0).clamp(320.0, max_card_w))
    } else {
        px(max_card_w)
    };
    let body_max_h = if vh.is_finite() && vh > 0.0 {
        px((vh - 180.0).clamp(140.0, 460.0))
    } else {
        px(460.0)
    };
    let rim_color = if is_mismatch {
        glass.danger_border
    } else {
        glass.subtle_border
    };

    let mut shadows = glass.z5_shadow();
    if is_mismatch {
        shadows.push(BoxShadow {
            color: rgb_to_hsla(theme.palette.colors.danger, 0.18),
            offset: point(px(0.0), px(0.0)),
            blur_radius: px(24.0),
            spread_radius: px(0.0),
            inset: false,
        });
    }

    let badge_fg = if is_mismatch {
        theme.danger
    } else {
        theme.warning
    };

    let header = div()
        .flex_shrink_0()
        .px(px(18.0))
        .pt(px(18.0))
        .pb(px(12.0))
        .flex()
        .flex_row()
        .items_start()
        .gap(px(12.0))
        .child(
            div()
                .w(px(36.0))
                .h(px(36.0))
                .flex_shrink_0()
                .rounded_full()
                .bg(if is_mismatch {
                    glass.danger_tint
                } else {
                    glass.warning_tint
                })
                .flex()
                .items_center()
                .justify_center()
                .child(render_icon(IconName::ShieldAlert, ICON_SECTION, badge_fg)),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(
                    div()
                        .text_size(px(15.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if is_mismatch {
                            theme.danger
                        } else {
                            theme.text
                        })
                        .child(if is_mismatch {
                            view.t("ssh.hostkey.title_mismatch").into_owned()
                        } else {
                            view.t("ssh.hostkey.title_unknown").into_owned()
                        }),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(theme.text_muted)
                        .child(if is_mismatch {
                            view.t_args("ssh.hostkey.desc_mismatch", &[("host", &host_addr)])
                        } else {
                            view.t_args("ssh.hostkey.desc_unknown", &[("host", &host_addr)])
                        }),
                ),
        );

    let mut body = div()
        .id("ssh-hostkey-body")
        .max_h(body_max_h)
        .overflow_y_scroll()
        .px(px(18.0))
        .pb(px(16.0))
        .flex()
        .flex_col()
        .gap(px(10.0));

    if let HostKeyStatus::Mismatch {
        expected_fingerprint,
    } = &prompt.status
    {
        body = body.child(
            div()
                .p(px(10.0))
                .rounded(px(8.0))
                .bg(glass.danger_tint)
                .border_1()
                .border_color(glass.danger_border)
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(
                    div()
                        .text_size(px(12.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.danger)
                        .child(view.t("ssh.hostkey.mitm_title").into_owned()),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(theme.text)
                        .child(view.t("ssh.hostkey.mitm_desc").into_owned()),
                ),
        );

        body = body.child(render_fingerprint_card(
            &host_addr,
            &prompt.key_type,
            &prompt.fingerprint_sha256,
            Some(expected_fingerprint.as_str()),
            view,
            &glass,
            sink,
        ));
    } else {
        body = body.child(render_fingerprint_card(
            &host_addr,
            &prompt.key_type,
            &prompt.fingerprint_sha256,
            None,
            view,
            &glass,
            sink,
        ));
    }

    let reject_sink = Rc::clone(sink);
    let once_sink = Rc::clone(sink);
    let save_sink = Rc::clone(sink);
    let hover_bg = glass.control_hover_bg;

    let white_fg: gpui::Hsla = rgba(0xFFFFFFFF).into();
    let accent_fg = if theme.palette.colors.accent.is_light() {
        rgb_to_hsla(theme.palette.colors.bg, 1.0)
    } else {
        white_fg
    };
    let danger_fg = if theme.palette.colors.danger.is_light() {
        rgb_to_hsla(theme.palette.colors.bg, 1.0)
    } else {
        white_fg
    };

    let reject_btn = if is_mismatch {
        div()
            .id("ssh-hostkey-reject")
            .flex_shrink_0()
            .h(px(32.0))
            .px(px(14.0))
            .rounded(px(7.0))
            .whitespace_nowrap()
            .cursor_pointer()
            .bg(theme.danger)
            .flex()
            .items_center()
            .text_size(px(12.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(danger_fg)
            .on_click(move |_ev, window, cx| {
                reject_sink(
                    HostAction::plugin_message(
                        PLUGIN_ID,
                        SshUiMessage::SubmitHostKeyDecision {
                            session_id,
                            request_id,
                            decision: HostKeyDecision::Reject,
                        },
                    ),
                    window,
                    cx,
                );
            })
            .child(view.t("ssh.hostkey.reject_disconnect").into_owned())
    } else {
        div()
            .id("ssh-hostkey-reject")
            .flex_shrink_0()
            .h(px(32.0))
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
                reject_sink(
                    HostAction::plugin_message(
                        PLUGIN_ID,
                        SshUiMessage::SubmitHostKeyDecision {
                            session_id,
                            request_id,
                            decision: HostKeyDecision::Reject,
                        },
                    ),
                    window,
                    cx,
                );
            })
            .child(view.t("ssh.hostkey.reject").into_owned())
    };

    let accept_once_btn = div()
        .id("ssh-hostkey-accept-once")
        .flex_shrink_0()
        .h(px(32.0))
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
            once_sink(
                HostAction::plugin_message(
                    PLUGIN_ID,
                    SshUiMessage::SubmitHostKeyDecision {
                        session_id,
                        request_id,
                        decision: HostKeyDecision::AcceptOnce,
                    },
                ),
                window,
                cx,
            );
        })
        .child(view.t("ssh.hostkey.accept_once").into_owned());

    let trust_save_btn = if is_mismatch {
        let d_hover = glass.danger_tint;
        div()
            .id("ssh-hostkey-trust-save")
            .flex_shrink_0()
            .h(px(32.0))
            .px(px(12.0))
            .rounded(px(7.0))
            .whitespace_nowrap()
            .cursor_pointer()
            .bg(rgba(0x00000000))
            .border_1()
            .border_color(glass.danger_border)
            .flex()
            .items_center()
            .text_size(px(12.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme.danger)
            .hover(move |s| s.bg(d_hover))
            .on_click(move |_ev, window, cx| {
                save_sink(
                    HostAction::plugin_message(
                        PLUGIN_ID,
                        SshUiMessage::SubmitHostKeyDecision {
                            session_id,
                            request_id,
                            decision: HostKeyDecision::AcceptAndSave,
                        },
                    ),
                    window,
                    cx,
                );
            })
            .child(view.t("ssh.hostkey.trust_save").into_owned())
    } else {
        div()
            .id("ssh-hostkey-trust-save")
            .flex_shrink_0()
            .h(px(32.0))
            .px(px(14.0))
            .rounded(px(7.0))
            .whitespace_nowrap()
            .cursor_pointer()
            .bg(theme.accent)
            .flex()
            .items_center()
            .text_size(px(12.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(accent_fg)
            .on_click(move |_ev, window, cx| {
                save_sink(
                    HostAction::plugin_message(
                        PLUGIN_ID,
                        SshUiMessage::SubmitHostKeyDecision {
                            session_id,
                            request_id,
                            decision: HostKeyDecision::AcceptAndSave,
                        },
                    ),
                    window,
                    cx,
                );
            })
            .child(view.t("ssh.hostkey.trust_save").into_owned())
    };

    let footer = div()
        .flex_shrink_0()
        .px(px(18.0))
        .py(px(12.0))
        .border_t_1()
        .border_color(glass.divider)
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(reject_btn)
        .child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(8.0))
                .child(accept_once_btn)
                .child(trust_save_btn),
        );

    let card = div()
        .id("ssh-hostkey-modal-card")
        .w(card_width)
        .rounded(px(12.0))
        .overflow_hidden()
        .bg(glass.z5_modal)
        .border_1()
        .border_color(rim_color)
        .shadow(shadows)
        .relative()
        .flex()
        .flex_col()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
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
        .id("ssh-hostkey-modal-scrim")
        .absolute()
        .inset_0()
        .occlude()
        .bg(glass.z5_scrim)
        .flex()
        .items_center()
        .justify_center()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        .on_scroll(|_, _, cx| cx.stop_propagation())
        .child(view.motion.wrap_modal_enter(
            "ssh-hostkey-card-enter",
            view.reduce_motion,
            card,
        ))
        .into_any_element()
}

fn render_fingerprint_card(
    host_addr: &str,
    key_type: &str,
    received_fp: &str,
    expected_fp: Option<&str>,
    view: &WorkspaceRenderView<'_>,
    glass: &GlassTokens,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme;
    let copy_sink = Rc::clone(sink);
    let fp_copy = received_fp.to_string();
    let hover_bg = glass.control_hover_bg;

    let mut card = div()
        .p(px(12.0))
        .rounded(px(8.0))
        .overflow_hidden()
        .bg(glass.control_bg)
        .border_1()
        .border_color(glass.subtle_border)
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(
            div()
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
                        .gap(px(6.0))
                        .child(
                            div()
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .text_size(px(11.0))
                                .text_color(theme.text_muted)
                                .child(view.t("ssh.hostkey.label_host").into_owned()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(12.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.text)
                                .truncate()
                                .child(host_addr.to_string()),
                        ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .px(px(6.0))
                        .py(px(2.0))
                        .rounded(px(4.0))
                        .bg(glass.pill_bg)
                        .text_size(px(10.5))
                        .text_color(theme.accent)
                        .child(key_type.to_string()),
                ),
        );

    if let Some(expected) = expected_fp {
        card = card.child(
            div()
                .flex()
                .flex_col()
                .gap(px(3.0))
                .child(
                    div()
                        .text_size(px(10.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text_muted)
                        .child(view.t("ssh.hostkey.expected_fp").into_owned()),
                )
                .child(
                    div()
                        .id("ssh-hostkey-expected-fp")
                        .w_full()
                        .p(px(7.0))
                        .rounded(px(5.0))
                        .overflow_x_scroll()
                        .whitespace_nowrap()
                        .bg(glass.pill_bg)
                        .font_family(platform_mono_font())
                        .text_size(px(11.0))
                        .text_color(theme.text_muted)
                        .child(expected.to_string()),
                ),
        );
    }

    card = card.child(
        div()
            .flex()
            .flex_col()
            .gap(px(3.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .min_w_0()
                            .text_size(px(10.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(if expected_fp.is_some() {
                                theme.danger
                            } else {
                                theme.text_muted
                            })
                            .truncate()
                            .child(if expected_fp.is_some() {
                                view.t("ssh.hostkey.received_fp").into_owned()
                            } else {
                                view.t("ssh.hostkey.fp").into_owned()
                            }),
                    )
                    .child(
                        div()
                            .id("ssh-hostkey-copy-fp")
                            .flex_shrink_0()
                            .h(px(22.0))
                            .px(px(6.0))
                            .rounded(px(4.0))
                            .whitespace_nowrap()
                            .cursor_pointer()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(4.0))
                            .text_size(px(10.5))
                            .text_color(theme.text_muted)
                            .hover(move |s| s.bg(hover_bg))
                            .on_click(move |_ev, window, cx| {
                                copy_sink(HostAction::WriteClipboard(fp_copy.clone()), window, cx);
                            })
                            .child(
                                render_icon(IconName::Copy, ICON_SM, theme.text_muted)
                                    .flex_shrink_0(),
                            )
                            .child(view.t("ssh.hostkey.copy").into_owned()),
                    ),
            )
            .child(
                div()
                    .id("ssh-hostkey-received-fp")
                    .w_full()
                    .p(px(7.0))
                    .rounded(px(5.0))
                    .overflow_x_scroll()
                    .whitespace_nowrap()
                    .bg(glass.pill_bg)
                    .border_1()
                    .border_color(if expected_fp.is_some() {
                        glass.danger_border
                    } else {
                        rgba(0x00000000).into()
                    })
                    .font_family(platform_mono_font())
                    .text_size(px(11.0))
                    .text_color(theme.text)
                    .child(received_fp.to_string()),
            ),
    );

    card.into_any_element()
}

/// Renders the Z5 interactive SSH Password / Key Passphrase / Keyboard-Interactive modal.
pub fn render_auth_modal(
    prompt: &AuthPrompt,
    ui_state: &SshUiState,
    vault_label: &str,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme;
    let glass = GlassTokens::from_theme(theme);
    let session_id = prompt.session_id;
    let request_id = prompt.request_id;
    let target_pill = format!("{}@{}", prompt.username, prompt.host);

    let (header_icon, title, subtitle, server_callout, force_echo, placeholder) = match &prompt.kind
    {
        AuthPromptKind::Password => (
            IconName::Lock,
            view.t("ssh.auth.title_password").into_owned(),
            view.t_args("ssh.auth.subtitle_password", &[("target", &target_pill)]),
            None,
            false,
            view.t("ssh.auth.placeholder_password").into_owned(),
        ),
        AuthPromptKind::KeyPassphrase { key_path } => {
            let path_display = key_path.display().to_string();
            (
                IconName::Key,
                view.t("ssh.auth.title_passphrase").into_owned(),
                view.t_args("ssh.auth.subtitle_passphrase", &[("path", &path_display)]),
                None,
                false,
                view.t("ssh.auth.placeholder_passphrase").into_owned(),
            )
        }
        AuthPromptKind::KeyboardInteractive {
            instruction,
            prompt: kbi_prompt,
            echo,
        } => {
            let callout = if !instruction.trim().is_empty() && !kbi_prompt.trim().is_empty() {
                Some(format!("{instruction}\n{kbi_prompt}"))
            } else if !kbi_prompt.trim().is_empty() {
                Some(kbi_prompt.clone())
            } else if !instruction.trim().is_empty() {
                Some(instruction.clone())
            } else {
                None
            };
            (
                IconName::Lock,
                view.t("ssh.auth.title_kbi").into_owned(),
                view.t_args("ssh.auth.subtitle_kbi", &[("target", &target_pill)]),
                callout,
                *echo,
                view.t("ssh.auth.placeholder_kbi").into_owned(),
            )
        }
    };

    let show_plain = force_echo || ui_state.auth_secret_visible;
    let display_value = if show_plain {
        ui_state.auth_input.clone()
    } else {
        "•".repeat(ui_state.auth_input.chars().count())
    };
    let input_focused = ui_state.focused_input == Some(SshInputFocus::AuthSecret);

    let focus_sink = Rc::clone(sink);
    let toggle_sink = Rc::clone(sink);
    let remember_sink = Rc::clone(sink);
    let cancel_sink = Rc::clone(sink);
    let submit_sink = Rc::clone(sink);

    let hover_bg = glass.control_hover_bg;
    let accent_fg = if theme.palette.colors.accent.is_light() {
        rgb_to_hsla(theme.palette.colors.bg, 1.0)
    } else {
        rgba(0xFFFFFFFF).into()
    };

    let vw = f32::from(view.viewport_size.width);
    let vh = f32::from(view.viewport_size.height);
    let card_w = if vw.is_finite() && vw > 0.0 {
        (vw - 32.0).clamp(300.0, 410.0)
    } else {
        410.0
    };
    let body_max_h = if vh.is_finite() && vh > 0.0 {
        (vh - 180.0).clamp(160.0, 420.0)
    } else {
        420.0
    };

    let header = div()
        .flex_shrink_0()
        .px(px(18.0))
        .pt(px(18.0))
        .pb(px(12.0))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(12.0))
        .child(
            div()
                .w(px(36.0))
                .h(px(36.0))
                .flex_shrink_0()
                .rounded_full()
                .bg(glass.accent_tint)
                .flex()
                .items_center()
                .justify_center()
                .child(render_icon(header_icon, ICON_SECTION, theme.accent)),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .flex_col()
                .gap(px(3.0))
                .child(
                    div()
                        .text_size(px(15.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text)
                        .child(title),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(theme.text_muted)
                        .truncate()
                        .child(subtitle),
                ),
        );

    let mut body = div()
        .id("ssh-auth-body")
        .max_h(px(body_max_h))
        .overflow_y_scroll()
        .px(px(18.0))
        .pb(px(16.0))
        .flex()
        .flex_col()
        .gap(px(10.0));

    if let Some(callout) = server_callout {
        body = body.child(
            div()
                .id("ssh-auth-server-callout")
                .max_h(px(160.0))
                .overflow_y_scroll()
                .p(px(10.0))
                .rounded(px(7.0))
                .bg(glass.control_bg)
                .border_1()
                .border_color(glass.subtle_border)
                .font_family(platform_mono_font())
                .text_size(px(11.0))
                .text_color(theme.text)
                .child(callout),
        );
    }

    let input_content = if display_value.is_empty() {
        div()
            .flex_1()
            .min_w(px(0.0))
            .overflow_hidden()
            .flex()
            .flex_row()
            .items_center()
            .child(if input_focused {
                div()
                    .w(px(1.5))
                    .h(px(15.0))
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
                    .text_size(px(13.0))
                    .text_color(theme.text_muted)
                    .truncate()
                    .child(placeholder),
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
                    .text_size(px(13.0))
                    .text_color(theme.text)
                    .truncate()
                    .child(display_value),
            )
            .child(if input_focused {
                div()
                    .w(px(1.5))
                    .h(px(15.0))
                    .ml(px(1.0))
                    .flex_shrink_0()
                    .bg(theme.accent)
                    .into_any_element()
            } else {
                div().into_any_element()
            })
    };

    if let Some(hint) = &prompt.status_hint
        && ui_state.auth_error.is_none()
    {
        body = body.child(
            div()
                .px(px(10.0))
                .py(px(7.0))
                .rounded(px(7.0))
                .bg(glass.warning_tint)
                .border_1()
                .border_color(glass.warning_border)
                .text_size(px(11.5))
                .text_color(theme.warning)
                .child(hint.clone()),
        );
    }

    body = body.child(
        div()
            .id("ssh-auth-secret-input")
            .h(px(36.0))
            .px(px(10.0))
            .rounded(px(7.0))
            .overflow_hidden()
            .cursor_text()
            .bg(glass.control_bg)
            .border_1()
            .border_color(if input_focused {
                theme.accent
            } else {
                glass.subtle_border
            })
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .on_click(move |_ev, window, cx| {
                focus_sink(
                    HostAction::plugin_message(
                        PLUGIN_ID,
                        SshUiMessage::FocusInput(Some(SshInputFocus::AuthSecret)),
                    ),
                    window,
                    cx,
                );
            })
            .child(input_content)
            .child(
                div()
                    .id("ssh-auth-toggle-visibility")
                    .w(px(24.0))
                    .h(px(24.0))
                    .flex_shrink_0()
                    .rounded(px(5.0))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .justify_center()
                    .hover(move |s| s.bg(hover_bg))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_ev, window, cx| {
                        cx.stop_propagation();
                        toggle_sink(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                SshUiMessage::ToggleAuthVisibility,
                            ),
                            window,
                            cx,
                        );
                    })
                    .child(render_icon(
                        if show_plain {
                            IconName::EyeOff
                        } else {
                            IconName::Eye
                        },
                        ICON_INLINE,
                        theme.text_muted,
                    )),
            ),
    );

    if prompt.can_save {
        let checked = ui_state.auth_remember_credential;
        body = body.child(
            div()
                .id("ssh-auth-remember-toggle")
                .cursor_pointer()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .py(px(2.0))
                .on_click(move |_ev, window, cx| {
                    remember_sink(
                        HostAction::plugin_message(PLUGIN_ID, SshUiMessage::ToggleAuthRemember),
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
                            render_icon(IconName::Check, 11.0, accent_fg).into_any_element()
                        } else {
                            div().into_any_element()
                        }),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(12.0))
                        .text_color(theme.text)
                        .child(view.t_args("ssh.auth.save_in_vault", &[("vault", vault_label)])),
                ),
        );
    }

    if let Some(err) = &ui_state.auth_error {
        body = body.child(
            div()
                .px(px(10.0))
                .py(px(7.0))
                .rounded(px(7.0))
                .bg(glass.danger_tint)
                .border_1()
                .border_color(glass.danger_border)
                .text_size(px(11.5))
                .text_color(theme.danger)
                .child(err.clone()),
        );
    }

    let footer = div()
        .flex_shrink_0()
        .px(px(18.0))
        .py(px(12.0))
        .border_t_1()
        .border_color(glass.divider)
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .justify_end()
        .gap(px(8.0))
        .child(
            div()
                .id("ssh-auth-modal-cancel")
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
                            SshUiMessage::CancelAuthPrompt {
                                session_id,
                                request_id,
                            },
                        ),
                        window,
                        cx,
                    );
                })
                .child(view.t("ssh.editor.cancel").into_owned()),
        )
        .child(
            div()
                .id("ssh-auth-modal-submit")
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
                .text_color(accent_fg)
                .on_click(move |_ev, window, cx| {
                    submit_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            SshUiMessage::SubmitActiveAuthPrompt {
                                session_id,
                                request_id,
                            },
                        ),
                        window,
                        cx,
                    );
                })
                .child(view.t("ssh.auth.authenticate").into_owned()),
        );

    let card = div()
        .id("ssh-auth-modal-card")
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
        .id("ssh-auth-modal-scrim")
        .absolute()
        .inset_0()
        .occlude()
        .bg(glass.z5_scrim)
        .flex()
        .items_center()
        .justify_center()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        .on_scroll(|_, _, cx| cx.stop_propagation())
        .child(view.motion.wrap_modal_enter(
            "ssh-auth-card-enter",
            view.reduce_motion,
            card,
        ))
        .into_any_element()
}

/// Renders the non-blocking FIDO2 / YubiKey physical touch confirmation sheet
/// (`OverlayId("pawsh.ssh.hardware_touch")`), auto-dismissed on `HardwareKeyTouchCleared`.
pub fn render_hardware_key_touch_modal(
    prompt: &HardwareKeyTouchPrompt,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme;
    let glass = GlassTokens::from_theme(theme);
    let hover_bg = glass.control_hover_bg;
    let dismiss_sink = Rc::clone(sink);

    let vw = f32::from(view.viewport_size.width);
    let vh = f32::from(view.viewport_size.height);
    let card_w = if vw.is_finite() && vw > 0.0 {
        (vw - 32.0).clamp(300.0, 420.0)
    } else {
        420.0
    };
    let body_max_h = if vh.is_finite() && vh > 0.0 {
        (vh - 180.0).clamp(140.0, 380.0)
    } else {
        380.0
    };

    let card = div()
        .id("ssh-fido2-touch-card")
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
        .child(
            div()
                .flex_shrink_0()
                .px(px(18.0))
                .pt(px(18.0))
                .pb(px(12.0))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(12.0))
                .child(
                    div()
                        .w(px(38.0))
                        .h(px(38.0))
                        .flex_shrink_0()
                        .rounded_full()
                        .bg(glass.accent_tint)
                        .border_1()
                        .border_color(theme.accent)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(render_icon(IconName::Key, ICON_SECTION, theme.accent)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .flex()
                        .flex_col()
                        .gap(px(3.0))
                        .child(
                            div()
                                .text_size(px(15.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.text)
                                .child(view.t("ssh.fido2.title").into_owned()),
                        )
                        .child(
                            div()
                                .text_size(px(12.0))
                                .text_color(theme.text_muted)
                                .child(view.t_args(
                                    "ssh.fido2.subtitle",
                                    &[("host", &prompt.host)],
                                )),
                        ),
                ),
        )
        .child(
            div()
                .id("ssh-fido2-body")
                .max_h(px(body_max_h))
                .overflow_y_scroll()
                .px(px(18.0))
                .pb(px(14.0))
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(
                    div()
                        .p(px(10.0))
                        .rounded(px(8.0))
                        .bg(glass.control_bg)
                        .border_1()
                        .border_color(glass.subtle_border)
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .child(render_kv_row(
                            &view.t("ssh.fido2.key_type"),
                            &prompt.key_type,
                            theme,
                        ))
                        .child(render_kv_row(
                            &view.t("ssh.fido2.application"),
                            &prompt.application,
                            theme,
                        ))
                        .child(render_kv_row(
                            &view.t("ssh.fido2.fingerprint"),
                            &prompt.fingerprint,
                            theme,
                        )),
                )
                .child(
                    div()
                        .px(px(10.0))
                        .py(px(7.0))
                        .rounded(px(7.0))
                        .bg(glass.accent_tint)
                        .text_size(px(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.accent)
                        .child(view.t("ssh.fido2.waiting").into_owned()),
                ),
        )
        .child(
            div()
                .flex_shrink_0()
                .px(px(18.0))
                .py(px(10.0))
                .border_t_1()
                .border_color(glass.divider)
                .flex()
                .flex_row()
                .justify_end()
                .child(
                    div()
                        .id("ssh-fido2-touch-dismiss")
                        .flex_shrink_0()
                        .h(px(28.0))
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
                        .text_color(theme.text)
                        .hover(move |s| s.bg(hover_bg))
                        .on_click(move |_ev, window, cx| {
                            dismiss_sink(
                                HostAction::plugin_message(
                                    PLUGIN_ID,
                                    SshUiMessage::DismissHardwareTouch,
                                ),
                                window,
                                cx,
                            );
                        })
                        .child(view.t("ssh.editor.cancel").into_owned()),
                ),
        );

    div()
        .id("ssh-fido2-touch-scrim")
        .absolute()
        .inset_0()
        .occlude()
        .bg(glass.z5_scrim)
        .flex()
        .items_center()
        .justify_center()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        .on_scroll(|_, _, cx| cx.stop_propagation())
        .child(view.motion.wrap_modal_enter(
            "ssh-fido2-touch-enter",
            view.reduce_motion,
            card,
        ))
        .into_any_element()
}

fn render_kv_row(label: &str, value: &str, theme: &ResolvedTheme) -> AnyElement {
    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_size(px(11.0))
                .text_color(theme.text_muted)
                .child(label.to_string()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_right()
                .font_family(platform_mono_font())
                .text_size(px(11.0))
                .text_color(theme.text)
                .truncate()
                .child(value.to_string()),
        )
        .into_any_element()
}
