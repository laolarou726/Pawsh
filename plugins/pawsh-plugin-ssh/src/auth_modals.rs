//! Z5 blocking security & authentication sheets for `pawsh-plugin-ssh`:
//!
//! 1. [`render_host_key_modal`]: Unknown SSH Host Fingerprint confirmation & Host Key
//!    Mismatch (MITM) alert (`OverlayId("pawsh.ssh.host_key")`).
//! 2. [`render_auth_modal`]: Interactive SSH Password, Private Key Passphrase, and
//!    Keyboard-Interactive / 2FA challenge sheet (`OverlayId("pawsh.ssh.auth")`).
//! 3. [`render_hardware_key_touch_modal`]: Non-blocking FIDO2 / YubiKey physical touch
//!    confirmation sheet (`OverlayId("pawsh.ssh.hardware_touch")`).

use crate::PLUGIN_ID;
use crate::state::{HardwareKeyTouchPrompt, SshInputFocus, SshUiMessage, SshUiState};
use gpui::{
    AnyElement, ElementId, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    StatefulInteractiveElement, Styled, div, px,
};
use pawsh_plugin_api::HostAction;
use pawsh_ssh::{AuthPrompt, AuthPromptKind, HostKeyDecision, HostKeyPrompt, HostKeyStatus};
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, Card, Checkbox, ControlSize, IconButton, Modal,
    SecretInput, StatusDot, TextInput, Tone,
};
use pawsh_ui::motion::{MotionPolicy, SmoothScrollExt};
use pawsh_ui::{
    GlassTokens, HostActionSink, ICON_SM, IconName, ResolvedTheme, WorkspaceRenderView,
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

/// Wraps a blocking Z5 `Modal` with `.occlude()` and mouse/scroll guards while active so
/// interactions never bleed through to the underlying terminal pane, and becomes click-through
/// while `exiting` during host `PresenceSlot` fade-out.
fn wrap_blocking_modal(guard_id: impl Into<ElementId>, exiting: bool, modal: Modal) -> AnyElement {
    let mut wrapper = div().id(guard_id).absolute().inset_0();
    if !exiting {
        wrapper = wrapper
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation());
    }
    wrapper.child(modal).into_any_element()
}

/// Renders the Z5 Unknown Host Key / Host Key Mismatch security verification modal.
pub fn render_host_key_modal(
    prompt: &HostKeyPrompt,
    prompt_seq: u64,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme;
    let glass = GlassTokens::from_theme(theme);
    let ct = &theme.components;
    let motion = view.effective_motion();
    let seq = prompt_seq as usize;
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
        (vw - 32.0).clamp(320.0, max_card_w)
    } else {
        max_card_w
    };
    let modal_max_h = if vh.is_finite() && vh > 0.0 {
        (vh - 40.0).max(240.0)
    } else {
        640.0
    };
    let body_max_h = if vh.is_finite() && vh > 0.0 {
        px((vh - 180.0).clamp(140.0, 460.0))
    } else {
        px(460.0)
    };

    let mut modal_theme = *ct;
    if is_mismatch {
        modal_theme.accent = theme.danger;
        modal_theme.border_overlay = glass.danger_border;
    } else {
        modal_theme.accent = theme.warning;
        modal_theme.border_overlay = theme.warning.alpha(0.55);
    }

    let title = if is_mismatch {
        view.t("ssh.hostkey.title_mismatch").into_owned()
    } else {
        view.t("ssh.hostkey.title_unknown").into_owned()
    };
    let subtitle = if is_mismatch {
        view.t_args("ssh.hostkey.desc_mismatch", &[("host", &host_addr)])
    } else {
        view.t_args("ssh.hostkey.desc_unknown", &[("host", &host_addr)])
    };

    let mut body = div()
        .id(("ssh-hostkey-body", seq))
        .min_h_0()
        .max_h(body_max_h)
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .smooth_scroll();

    if let HostKeyStatus::Mismatch {
        expected_fingerprint,
    } = &prompt.status
    {
        body = body
            .child(
                Banner::new(
                    ("ssh-hostkey-mitm-banner", seq),
                    view.t("ssh.hostkey.mitm_desc").into_owned(),
                    ct,
                )
                .title(view.t("ssh.hostkey.mitm_title").into_owned())
                .tone(Tone::Danger)
                .icon(IconName::ShieldAlert)
                .motion(motion),
            )
            .child(render_fingerprint_card(
                &host_addr,
                &prompt.key_type,
                &prompt.fingerprint_sha256,
                Some(expected_fingerprint.as_str()),
                view,
                &glass,
                motion,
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
            motion,
            sink,
        ));
    }

    let reject_sink = Rc::clone(sink);
    let once_sink = Rc::clone(sink);
    let save_sink = Rc::clone(sink);

    let reject_btn = Button::new(
        "ssh-hostkey-reject",
        if is_mismatch {
            view.t("ssh.hostkey.reject_disconnect").into_owned()
        } else {
            view.t("ssh.hostkey.reject").into_owned()
        },
        ct,
    )
    .variant(if is_mismatch {
        ButtonVariant::Danger
    } else {
        ButtonVariant::Secondary
    })
    .size(ControlSize::Md)
    .motion(motion)
    .on_click(move |window, cx| {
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
    });

    let accept_once_btn = Button::new(
        "ssh-hostkey-accept-once",
        view.t("ssh.hostkey.accept_once").into_owned(),
        ct,
    )
    .variant(if is_mismatch {
        ButtonVariant::Ghost
    } else {
        ButtonVariant::Secondary
    })
    .size(ControlSize::Md)
    .motion(motion)
    .on_click(move |window, cx| {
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
    });

    let trust_save_btn = Button::new(
        "ssh-hostkey-trust-save",
        view.t("ssh.hostkey.trust_save").into_owned(),
        ct,
    )
    .variant(if is_mismatch {
        ButtonVariant::DangerOutline
    } else {
        ButtonVariant::Primary
    })
    .size(ControlSize::Md)
    .motion(motion)
    .on_click(move |window, cx| {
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
    });

    let footer = div()
        .w_full()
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

    let modal = Modal::new(("ssh-hostkey-card-enter", seq), &modal_theme)
        .width(card_width)
        .max_width(max_card_w)
        .max_height(modal_max_h)
        .icon(IconName::ShieldAlert)
        .title(title)
        .subtitle(subtitle)
        .motion(motion)
        .footer(footer)
        .child(body);

    let exiting = view
        .active_overlay
        .is_none_or(|id| id.as_str() != crate::OVERLAY_HOST_KEY);
    wrap_blocking_modal(("ssh-hostkey-modal-scrim", seq), exiting, modal)
}

#[allow(clippy::too_many_arguments)]
fn render_fingerprint_card(
    host_addr: &str,
    key_type: &str,
    received_fp: &str,
    expected_fp: Option<&str>,
    view: &WorkspaceRenderView<'_>,
    glass: &GlassTokens,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme;
    let ct = &theme.components;
    let copy_sink = Rc::clone(sink);
    let fp_copy = received_fp.to_string();

    let mut content = div().w_full().flex().flex_col().gap(px(8.0)).child(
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
            .child(Badge::new(key_type.to_string(), ct).tone(Tone::Accent)),
    );

    if let Some(expected) = expected_fp {
        content = content.child(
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
                        .border_1()
                        .border_color(glass.subtle_border)
                        .font_family(platform_mono_font())
                        .text_size(px(11.0))
                        .text_color(theme.text_muted)
                        .child(expected.to_string())
                        .smooth_scroll(),
                ),
        );
    }

    content = content.child(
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
                        Button::new(
                            "ssh-hostkey-copy-fp",
                            view.t("ssh.hostkey.copy").into_owned(),
                            ct,
                        )
                        .variant(ButtonVariant::Ghost)
                        .size(ControlSize::Xs)
                        .icon(IconName::Copy)
                        .motion(motion)
                        .on_click(move |window, cx| {
                            copy_sink(HostAction::WriteClipboard(fp_copy.clone()), window, cx);
                        }),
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
                        glass.subtle_border
                    })
                    .font_family(platform_mono_font())
                    .text_size(px(11.0))
                    .text_color(theme.text)
                    .child(received_fp.to_string())
                    .smooth_scroll(),
            ),
    );

    Card::new(ct)
        .padding(12.0)
        .motion(motion)
        .child(content)
        .into_any_element()
}

/// Renders the Z5 interactive SSH Password / Key Passphrase / Keyboard-Interactive modal.
///
/// Includes the monotonic `ui_state.prompt_seq` in the modal animation ID so consecutive
/// queued auth prompts cleanly replay their entrance transition.
pub fn render_auth_modal(
    prompt: &AuthPrompt,
    ui_state: &SshUiState,
    vault_label: &str,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme;
    let ct = &theme.components;
    let motion = view.effective_motion();
    let seq = ui_state.prompt_seq as usize;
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

    let input_focused = ui_state.focused_input == Some(SshInputFocus::AuthSecret);
    let (auth_anchor, auth_cursor) = ui_state.input_selection(SshInputFocus::AuthSecret);
    let focus_sink = Rc::clone(sink);
    let sel_sink = Rc::clone(sink);
    let toggle_sink = Rc::clone(sink);
    let remember_sink = Rc::clone(sink);
    let cancel_sink = Rc::clone(sink);
    let submit_sink = Rc::clone(sink);

    let vw = f32::from(view.viewport_size.width);
    let vh = f32::from(view.viewport_size.height);
    let card_w = if vw.is_finite() && vw > 0.0 {
        (vw - 32.0).clamp(300.0, 410.0)
    } else {
        410.0
    };
    let modal_max_h = if vh.is_finite() && vh > 0.0 {
        (vh - 40.0).max(240.0)
    } else {
        560.0
    };
    let body_max_h = if vh.is_finite() && vh > 0.0 {
        (vh - 180.0).clamp(160.0, 420.0)
    } else {
        420.0
    };

    let mut body = div()
        .id(("ssh-auth-body", seq))
        .min_h_0()
        .max_h(px(body_max_h))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .smooth_scroll();

    if let Some(callout) = server_callout {
        body = body.child(
            Card::new(ct).padding(10.0).motion(motion).child(
                div()
                    .id(("ssh-auth-server-callout", seq))
                    .w_full()
                    .min_w_0()
                    .max_h(px(160.0))
                    .overflow_y_scroll()
                    .font_family(platform_mono_font())
                    .text_size(px(11.0))
                    .text_color(theme.text)
                    .child(callout)
                    .smooth_scroll(),
            ),
        );
    }

    if let Some(hint) = &prompt.status_hint
        && ui_state.auth_error.is_none()
    {
        body = body.child(
            Banner::new(("ssh-auth-hint", seq), hint.clone(), ct)
                .tone(Tone::Warning)
                .motion(motion),
        );
    }

    let input_el: AnyElement = if force_echo {
        TextInput::new(
            ("ssh-auth-secret-input", seq),
            ui_state.auth_input.clone(),
            ct,
        )
        .selection(auth_anchor, auth_cursor)
        .placeholder(placeholder)
        .focused(input_focused)
        .invalid(ui_state.auth_error.is_some())
        .size(ControlSize::Lg)
        .motion(motion)
        .on_focus(move |window, cx| {
            focus_sink(
                HostAction::plugin_message(
                    PLUGIN_ID,
                    SshUiMessage::FocusInput(Some(SshInputFocus::AuthSecret)),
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
                        focus: SshInputFocus::AuthSecret,
                        anchor,
                        cursor,
                    },
                ),
                window,
                cx,
            );
        })
        .into_any_element()
    } else {
        SecretInput::new(
            ("ssh-auth-secret-input", seq),
            ui_state.auth_input.clone(),
            ui_state.auth_secret_visible,
            IconName::Eye,
            IconName::EyeOff,
            ct,
        )
        .selection(auth_anchor, auth_cursor)
        .placeholder(placeholder)
        .focused(input_focused)
        .invalid(ui_state.auth_error.is_some())
        .size(ControlSize::Lg)
        .reveal_tooltips(
            view.t("ssh.tooltip.show_secret").into_owned(),
            view.t("ssh.tooltip.hide_secret").into_owned(),
        )
        .motion(motion)
        .on_focus(move |window, cx| {
            focus_sink(
                HostAction::plugin_message(
                    PLUGIN_ID,
                    SshUiMessage::FocusInput(Some(SshInputFocus::AuthSecret)),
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
                        focus: SshInputFocus::AuthSecret,
                        anchor,
                        cursor,
                    },
                ),
                window,
                cx,
            );
        })
        .on_toggle_reveal(move |window, cx| {
            toggle_sink(
                HostAction::plugin_message(PLUGIN_ID, SshUiMessage::ToggleAuthVisibility),
                window,
                cx,
            );
        })
        .into_any_element()
    };
    body = body.child(input_el);

    if prompt.can_save {
        body = body.child(
            Checkbox::new(
                ("ssh-auth-remember-toggle", seq),
                ui_state.auth_remember_credential,
                IconName::Check,
                ct,
            )
            .label(view.t_args("ssh.auth.save_in_vault", &[("vault", vault_label)]))
            .motion(motion)
            .on_toggle(move |window, cx| {
                remember_sink(
                    HostAction::plugin_message(PLUGIN_ID, SshUiMessage::ToggleAuthRemember),
                    window,
                    cx,
                );
            }),
        );
    }

    if let Some(err) = &ui_state.auth_error {
        body = body.child(
            Banner::new(("ssh-auth-error", seq), err.clone(), ct)
                .tone(Tone::Danger)
                .motion(motion),
        );
    }

    let footer = div()
        .w_full()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .justify_end()
        .gap(px(8.0))
        .child(
            Button::new(
                "ssh-auth-modal-cancel",
                view.t("ssh.editor.cancel").into_owned(),
                ct,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Md)
            .motion(motion)
            .on_click(move |window, cx| {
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
            }),
        )
        .child(
            Button::new(
                "ssh-auth-modal-submit",
                view.t("ssh.auth.authenticate").into_owned(),
                ct,
            )
            .variant(ButtonVariant::Primary)
            .size(ControlSize::Md)
            .motion(motion)
            .on_click(move |window, cx| {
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
            }),
        );

    let modal = Modal::new(("ssh-auth-card-enter", seq), ct)
        .width(card_w)
        .max_width(410.0)
        .max_height(modal_max_h)
        .icon(header_icon)
        .title(title)
        .subtitle(subtitle)
        .motion(motion)
        .footer(footer)
        .child(body);

    let exiting = view
        .active_overlay
        .is_none_or(|id| id.as_str() != crate::OVERLAY_AUTH);
    wrap_blocking_modal(("ssh-auth-modal-scrim", seq), exiting, modal)
}

/// Renders the non-blocking FIDO2 / YubiKey physical touch confirmation sheet
/// (`OverlayId("pawsh.ssh.hardware_touch")`), auto-dismissed on `HardwareKeyTouchCleared`.
pub fn render_hardware_key_touch_modal(
    prompt: &HardwareKeyTouchPrompt,
    prompt_seq: u64,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme;
    let ct = &theme.components;
    let motion = view.effective_motion();
    let seq = prompt_seq as usize;
    let dismiss_sink = Rc::clone(sink);
    let copy_fp_sink = Rc::clone(sink);
    let fp_copy = prompt.fingerprint.clone();

    let vw = f32::from(view.viewport_size.width);
    let vh = f32::from(view.viewport_size.height);
    let card_w = if vw.is_finite() && vw > 0.0 {
        (vw - 32.0).clamp(300.0, 420.0)
    } else {
        420.0
    };
    let modal_max_h = if vh.is_finite() && vh > 0.0 {
        (vh - 40.0).max(240.0)
    } else {
        520.0
    };
    let body_max_h = if vh.is_finite() && vh > 0.0 {
        (vh - 180.0).clamp(140.0, 380.0)
    } else {
        380.0
    };

    let fp_row = div()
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
                .child(view.t("ssh.fido2.fingerprint").into_owned()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_row()
                .items_center()
                .justify_end()
                .gap(px(4.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_right()
                        .font_family(platform_mono_font())
                        .text_size(px(11.0))
                        .text_color(theme.text)
                        .truncate()
                        .child(prompt.fingerprint.clone()),
                )
                .child(
                    IconButton::new(("ssh-fido2-copy-fp", seq), IconName::Copy, ct)
                        .variant(ButtonVariant::Ghost)
                        .box_size(20.0)
                        .icon_size(ICON_SM)
                        .tooltip(view.t("ssh.hostkey.copy").into_owned())
                        .motion(motion)
                        .on_click(move |window, cx| {
                            copy_fp_sink(HostAction::WriteClipboard(fp_copy.clone()), window, cx);
                        }),
                ),
        );

    let body = div()
        .id(("ssh-fido2-body", seq))
        .min_h_0()
        .max_h(px(body_max_h))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .smooth_scroll()
        .child(
            Card::new(ct).padding(10.0).motion(motion).child(
                div()
                    .w_full()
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
                    .child(fp_row),
            ),
        )
        .child(
            Card::new(ct)
                .tone(Tone::Accent)
                .padding(9.0)
                .motion(motion)
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            StatusDot::from_tone(Tone::Accent, ct)
                                .size(7.0)
                                .pulsing(("ssh-fido2-pulse", seq), true)
                                .motion(motion),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(11.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.accent)
                                .child(view.t("ssh.fido2.waiting").into_owned()),
                        ),
                ),
        );

    let footer = Button::new(
        "ssh-fido2-touch-dismiss",
        view.t("ssh.editor.cancel").into_owned(),
        ct,
    )
    .variant(ButtonVariant::Secondary)
    .size(ControlSize::Md)
    .motion(motion)
    .on_click(move |window, cx| {
        dismiss_sink(
            HostAction::plugin_message(PLUGIN_ID, SshUiMessage::DismissHardwareTouch),
            window,
            cx,
        );
    });

    let modal = Modal::new(("ssh-fido2-touch-enter", seq), ct)
        .width(card_w)
        .max_width(420.0)
        .max_height(modal_max_h)
        .icon(IconName::Key)
        .title(view.t("ssh.fido2.title").into_owned())
        .subtitle(view.t_args("ssh.fido2.subtitle", &[("host", &prompt.host)]))
        .motion(motion)
        .footer(footer)
        .child(body);

    let exiting = view
        .active_overlay
        .is_none_or(|id| id.as_str() != crate::OVERLAY_HARDWARE_TOUCH);
    wrap_blocking_modal(("ssh-fido2-touch-scrim", seq), exiting, modal)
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
