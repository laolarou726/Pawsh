//! Z5 blocking security & authentication sheets for `pawsh-plugin-ssh`:
//!
//! 1. [`render_host_key_modal`]: Unknown SSH Host Fingerprint confirmation & Host Key
//!    Mismatch (MITM) alert (`OverlayId("pawsh.ssh.host_key")`).
//! 2. [`render_auth_modal`]: Interactive SSH Password, Private Key Passphrase, and
//!    Keyboard-Interactive / 2FA challenge sheet (`OverlayId("pawsh.ssh.auth")`).

use crate::PLUGIN_ID;
use crate::state::{SshInputFocus, SshUiMessage, SshUiState};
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

    let card_width = if is_mismatch { px(490.0) } else { px(460.0) };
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
                            "Host Key Has Changed"
                        } else {
                            "Verify Unknown SSH Host"
                        }),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(theme.text_muted)
                        .child(if is_mismatch {
                            format!(
                                "The server key presented by '{host_addr}' does not match known_hosts."
                            )
                        } else {
                            format!(
                                "The authenticity of host '{host_addr}' cannot be established."
                            )
                        }),
                ),
        );

    let mut body = div()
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
                        .child("Possible Man-in-the-Middle Attack or Server Reprovisioning"),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(theme.text)
                        .child(
                            "Verify the fingerprint out-of-band before trusting a changed host key.",
                        ),
                ),
        );

        body = body.child(render_fingerprint_card(
            &host_addr,
            &prompt.key_type,
            &prompt.fingerprint_sha256,
            Some(expected_fingerprint.as_str()),
            theme,
            &glass,
            sink,
        ));
    } else {
        body = body.child(render_fingerprint_card(
            &host_addr,
            &prompt.key_type,
            &prompt.fingerprint_sha256,
            None,
            theme,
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

    let reject_btn = if is_mismatch {
        div()
            .id("ssh-hostkey-reject")
            .h(px(32.0))
            .px(px(14.0))
            .rounded(px(7.0))
            .cursor_pointer()
            .bg(theme.danger)
            .flex()
            .items_center()
            .text_size(px(12.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(white_fg)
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
            .child("Reject & Disconnect")
    } else {
        div()
            .id("ssh-hostkey-reject")
            .h(px(32.0))
            .px(px(12.0))
            .rounded(px(7.0))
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
            .child("Reject")
    };

    let accept_once_btn = div()
        .id("ssh-hostkey-accept-once")
        .h(px(32.0))
        .px(px(12.0))
        .rounded(px(7.0))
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
        .child("Accept Once");

    let trust_save_btn = if is_mismatch {
        let d_hover = glass.danger_tint;
        div()
            .id("ssh-hostkey-trust-save")
            .h(px(32.0))
            .px(px(12.0))
            .rounded(px(7.0))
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
            .child("Trust & Save")
    } else {
        div()
            .id("ssh-hostkey-trust-save")
            .h(px(32.0))
            .px(px(14.0))
            .rounded(px(7.0))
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
            .child("Trust & Save")
    };

    let footer = div()
        .px(px(18.0))
        .py(px(12.0))
        .border_t_1()
        .border_color(glass.divider)
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(reject_btn)
        .child(
            div()
                .flex()
                .flex_row()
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
        .bg(glass.z5_scrim)
        .flex()
        .items_center()
        .justify_center()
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
    theme: &ResolvedTheme,
    glass: &GlassTokens,
    sink: &HostActionSink,
) -> AnyElement {
    let copy_sink = Rc::clone(sink);
    let fp_copy = received_fp.to_string();
    let hover_bg = glass.control_hover_bg;

    let mut card = div()
        .p(px(12.0))
        .rounded(px(8.0))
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
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(theme.text_muted)
                                .child("Host"),
                        )
                        .child(
                            div()
                                .text_size(px(12.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.text)
                                .child(host_addr.to_string()),
                        ),
                )
                .child(
                    div()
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
                        .child("Expected (known_hosts)"),
                )
                .child(
                    div()
                        .p(px(7.0))
                        .rounded(px(5.0))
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
                    .child(
                        div()
                            .text_size(px(10.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(if expected_fp.is_some() {
                                theme.danger
                            } else {
                                theme.text_muted
                            })
                            .child(if expected_fp.is_some() {
                                "Received SHA-256 Fingerprint"
                            } else {
                                "SHA-256 Fingerprint"
                            }),
                    )
                    .child(
                        div()
                            .id("ssh-hostkey-copy-fp")
                            .h(px(22.0))
                            .px(px(6.0))
                            .rounded(px(4.0))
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
                            .child(render_icon(IconName::Copy, ICON_SM, theme.text_muted))
                            .child("Copy"),
                    ),
            )
            .child(
                div()
                    .p(px(7.0))
                    .rounded(px(5.0))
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
            "SSH Password",
            format!("Enter password for {target_pill}"),
            None,
            false,
            "Enter password…",
        ),
        AuthPromptKind::KeyPassphrase { key_path } => (
            IconName::Key,
            "Unlock Private Key",
            format!("Passphrase for {}", key_path.display()),
            None,
            false,
            "Enter key passphrase…",
        ),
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
                "SSH Verification",
                format!("Challenge from {target_pill}"),
                callout,
                *echo,
                "Enter response…",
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
    let cancel_sink = Rc::clone(sink);
    let submit_sink = Rc::clone(sink);
    let secret_to_submit = ui_state.auth_input.clone();

    let hover_bg = glass.control_hover_bg;
    let accent_fg = if theme.palette.colors.accent.is_light() {
        rgb_to_hsla(theme.palette.colors.bg, 1.0)
    } else {
        rgba(0xFFFFFFFF).into()
    };

    let header = div()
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
        .px(px(18.0))
        .pb(px(16.0))
        .flex()
        .flex_col()
        .gap(px(10.0));

    if let Some(callout) = server_callout {
        body = body.child(
            div()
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
            .flex()
            .flex_row()
            .items_center()
            .child(if input_focused {
                div()
                    .w(px(1.5))
                    .h(px(15.0))
                    .mr(px(2.0))
                    .bg(theme.accent)
                    .into_any_element()
            } else {
                div().into_any_element()
            })
            .child(
                div()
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

    body = body.child(
        div()
            .id("ssh-auth-secret-input")
            .h(px(36.0))
            .px(px(10.0))
            .rounded(px(7.0))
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
        .px(px(18.0))
        .py(px(12.0))
        .border_t_1()
        .border_color(glass.divider)
        .flex()
        .flex_row()
        .items_center()
        .justify_end()
        .gap(px(8.0))
        .child(
            div()
                .id("ssh-auth-modal-cancel")
                .h(px(30.0))
                .px(px(12.0))
                .rounded(px(7.0))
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
                .child("Cancel"),
        )
        .child(
            div()
                .id("ssh-auth-modal-submit")
                .h(px(30.0))
                .px(px(14.0))
                .rounded(px(7.0))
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
                            SshUiMessage::SubmitAuthResponse {
                                session_id,
                                request_id,
                                secret: secret_to_submit.clone(),
                            },
                        ),
                        window,
                        cx,
                    );
                })
                .child("Authenticate"),
        );

    let card = div()
        .id("ssh-auth-modal-card")
        .w(px(410.0))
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
        .bg(glass.z5_scrim)
        .flex()
        .items_center()
        .justify_center()
        .child(view.motion.wrap_modal_enter(
            "ssh-auth-card-enter",
            view.reduce_motion,
            card,
        ))
        .into_any_element()
}
