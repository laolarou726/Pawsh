//! Z5 interactive RDP Credentials prompt & TLS TOFU Certificate Verification modal
//! (`OVERLAY_RDP_PROMPT`).

use crate::PLUGIN_ID;
use crate::connect_modal::{render_secret_field, render_text_field};
use crate::i18n::RdpKey;
use crate::plugin::ActiveRdpPrompt;
use crate::rdp::tls::{TlsCertPromptInfo, TlsTrustDecision};
use crate::ui_plugin::{RdpInputFocus, RdpPromptInputState, RdpUiMsg};
use gpui_kit::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    StatefulInteractiveElement, Styled, div, px,
};
use pawsh_core::CoreKey;
use pawsh_plugin_api::HostAction;
use pawsh_ui::components::{Banner, Button, ButtonVariant, Card, ControlSize, Modal, Tone};
use pawsh_ui::ui_rem;
use pawsh_ui::{HostActionSink, IconName, WorkspaceRenderView};
use std::rc::Rc;

/// Renders the currently queued interactive RDP prompt (Credentials or TLS TOFU certificate check).
pub fn render_rdp_prompt_modal(
    prompt: &ActiveRdpPrompt,
    input_state: &RdpPromptInputState,
    focused_input: Option<RdpInputFocus>,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    match prompt {
        ActiveRdpPrompt::Credentials { endpoint, .. } => {
            render_credentials_modal(endpoint, input_state, focused_input, view, sink)
        }
        ActiveRdpPrompt::TlsCertificate { info, .. } => render_tls_cert_modal(info, view, sink),
    }
}

fn render_credentials_modal(
    endpoint: &str,
    input_state: &RdpPromptInputState,
    focused_input: Option<RdpInputFocus>,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let motion = view.effective_motion();
    let cancel_sink = Rc::clone(sink);
    let dismiss_sink = Rc::clone(sink);
    let submit_sink = Rc::clone(sink);

    let modal = Modal::new("rdp-cred-prompt-modal", ct)
        .width(460.0)
        .max_height(520.0)
        .scrollable(true)
        .icon(IconName::Lock)
        .title(view.msg(RdpKey::PromptCredTitle))
        .subtitle(view.fmt(RdpKey::prompt_cred_subtitle(endpoint)))
        .motion(motion)
        .on_dismiss(move |w, cx| {
            dismiss_sink(
                HostAction::plugin_message(PLUGIN_ID, RdpUiMsg::CancelPrompt),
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
                    Button::new("rdp-prompt-cancel", view.msg(CoreKey::CommonCancel), ct)
                        .variant(ButtonVariant::Ghost)
                        .size(ControlSize::Sm)
                        .motion(motion)
                        .on_click(move |w, cx| {
                            cancel_sink(
                                HostAction::plugin_message(PLUGIN_ID, RdpUiMsg::CancelPrompt),
                                w,
                                cx,
                            );
                        }),
                )
                .child(
                    Button::new("rdp-prompt-submit", view.msg(RdpKey::DialogBtnConnect), ct)
                        .variant(ButtonVariant::Primary)
                        .size(ControlSize::Sm)
                        .motion(motion)
                        .on_click(move |w, cx| {
                            submit_sink(
                                HostAction::plugin_message(
                                    PLUGIN_ID,
                                    RdpUiMsg::SubmitCredentialsPrompt,
                                ),
                                w,
                                cx,
                            );
                        }),
                ),
        )
        .child(render_text_field(
            view.msg(RdpKey::DialogFieldUsername),
            &input_state.username,
            view.msg(RdpKey::DialogPlaceholderUsername),
            RdpInputFocus::PromptUsername,
            focused_input,
            false,
            view,
            motion,
            sink,
        ))
        .child(render_text_field(
            view.msg(RdpKey::DialogFieldDomain),
            &input_state.domain,
            view.msg(RdpKey::DialogPlaceholderDomain),
            RdpInputFocus::PromptDomain,
            focused_input,
            false,
            view,
            motion,
            sink,
        ))
        .child(render_secret_field(
            view.msg(RdpKey::DialogFieldPassword),
            &input_state.password,
            input_state.password_visible,
            "",
            RdpInputFocus::PromptPassword,
            focused_input,
            RdpUiMsg::TogglePromptPasswordVisibility,
            view,
            motion,
            sink,
        ));

    wrap_blocking_modal("rdp-cred-prompt-scrim", modal)
}

fn render_tls_cert_modal(
    info: &TlsCertPromptInfo,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme;
    let ct = &theme.components;
    let motion = view.effective_motion();

    let mut modal_theme = *ct;
    if info.is_mismatch {
        modal_theme.accent = theme.danger;
    } else {
        modal_theme.accent = theme.warning;
    }

    let title = if info.is_mismatch {
        view.msg(RdpKey::PromptTlsMismatchTitle)
    } else {
        view.msg(RdpKey::PromptTlsTitle)
    };
    let banner_msg = if info.is_mismatch {
        view.fmt(RdpKey::prompt_tls_mismatch_warning(&info.endpoint))
    } else {
        view.fmt(RdpKey::prompt_tls_first_seen(&info.endpoint))
    };

    let reject_sink = Rc::clone(sink);
    let dismiss_sink = Rc::clone(sink);
    let once_sink = Rc::clone(sink);
    let save_sink = Rc::clone(sink);

    let mut card_col = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(
            div()
                .text_size(ui_rem(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text_muted)
                .child(view.msg(RdpKey::PromptTlsFingerprint)),
        )
        .child(
            div()
                .id("rdp-tls-fp-scroll")
                .w_full()
                .min_w(ui_rem(0.0))
                .overflow_x_scroll()
                .whitespace_nowrap()
                .text_size(ui_rem(11.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text)
                .child(info.fingerprint_display.clone()),
        );

    if let Some(ref prev) = info.previous_fingerprint_display {
        card_col = card_col
            .child(
                div()
                    .text_size(ui_rem(11.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.danger)
                    .child(view.msg(RdpKey::PromptTlsExpectedFingerprint)),
            )
            .child(
                div()
                    .id("rdp-tls-prev-fp-scroll")
                    .w_full()
                    .min_w(ui_rem(0.0))
                    .overflow_x_scroll()
                    .whitespace_nowrap()
                    .text_size(ui_rem(11.5))
                    .text_color(theme.text_muted)
                    .child(prev.clone()),
            );
    }

    card_col = card_col
        .child(
            div()
                .text_size(ui_rem(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text_muted)
                .child(view.msg(RdpKey::PromptTlsReason)),
        )
        .child(
            div()
                .text_size(ui_rem(11.0))
                .text_color(theme.text_muted)
                .child(info.validation_error.clone()),
        );

    let modal = Modal::new("rdp-tls-prompt-modal", &modal_theme)
        .width(520.0)
        .max_height(560.0)
        .scrollable(true)
        .icon(IconName::ShieldAlert)
        .title(title)
        .motion(motion)
        .on_dismiss(move |w, cx| {
            dismiss_sink(
                HostAction::plugin_message(
                    PLUGIN_ID,
                    RdpUiMsg::ResolveTlsPrompt(TlsTrustDecision::Reject),
                ),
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
                .justify_between()
                .gap(ui_rem(8.0))
                .child(
                    Button::new("rdp-tls-reject", view.msg(RdpKey::PromptBtnReject), ct)
                        .variant(ButtonVariant::Danger)
                        .size(ControlSize::Sm)
                        .motion(motion)
                        .on_click(move |w, cx| {
                            reject_sink(
                                HostAction::plugin_message(
                                    PLUGIN_ID,
                                    RdpUiMsg::ResolveTlsPrompt(TlsTrustDecision::Reject),
                                ),
                                w,
                                cx,
                            );
                        }),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(ui_rem(6.0))
                        .child(
                            Button::new("rdp-tls-once", view.msg(RdpKey::PromptBtnTrustOnce), ct)
                                .variant(ButtonVariant::Secondary)
                                .size(ControlSize::Sm)
                                .motion(motion)
                                .on_click(move |w, cx| {
                                    once_sink(
                                        HostAction::plugin_message(
                                            PLUGIN_ID,
                                            RdpUiMsg::ResolveTlsPrompt(TlsTrustDecision::TrustOnce),
                                        ),
                                        w,
                                        cx,
                                    );
                                }),
                        )
                        .child(
                            Button::new("rdp-tls-save", view.msg(RdpKey::PromptBtnTrustSave), ct)
                                .variant(ButtonVariant::Primary)
                                .size(ControlSize::Sm)
                                .motion(motion)
                                .on_click(move |w, cx| {
                                    save_sink(
                                        HostAction::plugin_message(
                                            PLUGIN_ID,
                                            RdpUiMsg::ResolveTlsPrompt(
                                                TlsTrustDecision::TrustAndSave,
                                            ),
                                        ),
                                        w,
                                        cx,
                                    );
                                }),
                        ),
                ),
        )
        .child(
            Banner::new("rdp-tls-banner", banner_msg, ct)
                .tone(if info.is_mismatch {
                    Tone::Danger
                } else {
                    Tone::Warning
                })
                .motion(motion),
        )
        .child(Card::new(ct).padding(10.0).motion(motion).child(card_col));

    wrap_blocking_modal("rdp-tls-prompt-scrim", modal)
}

fn wrap_blocking_modal(id: &'static str, modal: Modal) -> AnyElement {
    div()
        .id(id)
        .absolute()
        .inset_0()
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        .on_scroll(|_, _, cx| cx.stop_propagation())
        .child(modal)
        .into_any_element()
}
