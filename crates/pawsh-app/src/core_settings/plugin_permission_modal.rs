//! Z5 External Plugin Install & Permission Approval Modal (`P6.1`).
//!
//! Displays package metadata, SHA-256 checksum, `api_version` & `min_pawsh_version` compatibility,
//! Ed25519 signature verification status (`Verified Signature` / `Unsigned` / `Invalid Signature`),
//! interactive per-capability toggles, and declared `NETWORK_IO` / `FILESYSTEM_READ` scopes.

use crate::core_settings::plugin_browser::{
    CapabilityRiskUi, PendingPluginPermissionModal, PluginBrowserAction, PluginSignatureBadge,
    capability_i18n_keys, format_inline_plugin_meta, render_signature_badge,
};
use crate::core_settings::plugins_tab::{CorePluginsAction, CorePluginsCallback};
use crate::i18n::ExternalPluginKey;
use crate::workbench::a11y::{
    A11Y_NODE_PLUGIN_PERM_APPROVE, A11Y_NODE_PLUGIN_PERM_CANCEL, A11Y_NODE_PLUGIN_PERM_LIST,
};
use gpui_kit::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    StatefulInteractiveElement, Styled, div, px,
};
use pawsh_components::{
    Badge, Banner, Button, ButtonVariant, Card, ControlSize, Modal, Switch, Tone,
};
use pawsh_core::I18nSnapshot;
use pawsh_motion::{MotionPolicy, PresencePhase, SmoothScrollExt};
use pawsh_ui::I18nUiExt;
use pawsh_ui::a11y::A11yNodeId;
use pawsh_ui::icons::IconName;
use pawsh_ui::theme_runtime::ResolvedTheme;
use pawsh_ui::ui_rem;
use std::rc::Rc;

/// Bundled props for the Z5 External Plugin Install & Permission Approval Modal.
pub struct PluginPermissionModalProps<'a> {
    pub pending: &'a PendingPluginPermissionModal,
    pub focused_a11y_node: Option<A11yNodeId>,
    pub presence: (PresencePhase, f32),
    pub i18n: &'a I18nSnapshot,
    pub theme: &'a ResolvedTheme,
    pub motion: MotionPolicy,
}

/// Renders the Z5 External Plugin Install & Permission Approval Modal (`P6.1`).
pub fn render_plugin_permission_modal(
    props: &PluginPermissionModalProps<'_>,
    on_action: &CorePluginsCallback,
) -> AnyElement {
    let (phase, progress) = props.presence;
    if !phase.is_mounted() {
        return div().into_any_element();
    }

    let pending = props.pending;
    let i18n = props.i18n;
    let theme = props.theme;
    let ct = &theme.components;
    let motion = props.motion;
    let exiting = phase.is_exiting();
    let can_approve = pending.can_approve() && !exiting;
    let muted_fg = if ct.high_contrast {
        ct.text
    } else {
        ct.text_muted
    };

    let sha_short = if pending.sha256.len() > 24 {
        format!("{}…", &pending.sha256[..24])
    } else {
        pending.sha256.clone()
    };

    let mut meta_badges = div()
        .w_full()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(ui_rem(6.0))
        .child(div().text_size(ui_rem(10.5)).text_color(muted_fg).child(
            format_inline_plugin_meta(
                pending.runtime,
                pending.api_version,
                pending.min_pawsh_version.as_deref(),
                i18n,
            ),
        ));
    if !pending.compatible {
        meta_badges = meta_badges.child(
            Badge::new(i18n.msg_shared(ExternalPluginKey::ExtPluginsCompatBad), ct)
                .tone(Tone::Danger)
                .size(ControlSize::Xs),
        );
    }
    meta_badges = meta_badges.child(render_signature_badge(&pending.signature, i18n, ct));

    let meta_card = Card::new(ct)
        .padding(10.0)
        .gap(5.0)
        .motion(motion)
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(ui_rem(8.0))
                .child(
                    div()
                        .text_size(ui_rem(13.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(ct.text)
                        .truncate()
                        .child(format!("{} v{}", pending.name, pending.version)),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(ui_rem(10.5))
                        .text_color(muted_fg)
                        .child(pending.author.clone()),
                ),
        )
        .child(
            div()
                .w_full()
                .text_size(ui_rem(11.0))
                .text_color(muted_fg)
                .child(pending.description.clone()),
        )
        .child(meta_badges)
        .child(
            div()
                .w_full()
                .text_size(ui_rem(10.0))
                .font_family("monospace")
                .text_color(muted_fg)
                .truncate()
                .child(format!(
                    "{}: {}  ·  {}: {}",
                    i18n.msg(ExternalPluginKey::ExtPermModalSha256),
                    sha_short,
                    i18n.msg(ExternalPluginKey::ExtPermModalSource),
                    pending.source_label
                )),
        );

    let mut body = div()
        .w_full()
        .min_w(px(0.0))
        .flex()
        .flex_col()
        .gap(ui_rem(10.0))
        .child(
            div()
                .w_full()
                .text_size(ui_rem(12.0))
                .text_color(ct.text)
                .child(i18n.msg_shared(ExternalPluginKey::ExtPermModalSubtitle)),
        )
        .child(meta_card);

    if !pending.compatible {
        let msg = pending.incompatibility_reason.clone().unwrap_or_else(|| {
            i18n.msg(ExternalPluginKey::ExtPermModalIncompatWarn)
                .to_string()
        });
        body = body.child(
            Banner::new("ext-perm-incompat-banner", msg, ct)
                .icon(IconName::ShieldAlert)
                .tone(Tone::Danger)
                .motion(motion),
        );
    }

    match &pending.signature {
        PluginSignatureBadge::Invalid { reason } => {
            body = body.child(
                Banner::new(
                    "ext-perm-invalid-sig-banner",
                    format!(
                        "{} ({reason})",
                        i18n.msg(ExternalPluginKey::ExtPermModalInvalidSigWarn)
                    ),
                    ct,
                )
                .icon(IconName::ShieldAlert)
                .tone(Tone::Danger)
                .motion(motion),
            );
        }
        PluginSignatureBadge::Unsigned => {
            body = body.child(
                Banner::new(
                    "ext-perm-unsigned-banner",
                    i18n.msg_shared(ExternalPluginKey::ExtPermModalUnsignedWarn),
                    ct,
                )
                .icon(IconName::AlertTriangle)
                .tone(Tone::Warning)
                .motion(motion),
            );
        }
        PluginSignatureBadge::Verified { .. } => {}
    }

    let mut caps_list = div()
        .id("ext-perm-modal-caps-scroll")
        .w_full()
        .max_h(ui_rem(220.0))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap(ui_rem(7.0))
        .child(
            div()
                .text_size(ui_rem(10.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(muted_fg)
                .child(i18n.msg_shared(ExternalPluginKey::ExtPermModalRequestedCaps)),
        );

    if pending.capabilities.is_empty() {
        caps_list = caps_list.child(
            div()
                .text_size(ui_rem(11.0))
                .text_color(muted_fg)
                .child(i18n.msg_shared(ExternalPluginKey::ExtPermModalNoCaps)),
        );
    } else {
        for cap in &pending.capabilities {
            let (title_key, desc_key) = capability_i18n_keys(&cap.canonical_key);
            let cap_bit = cap.bit;
            let toggle_cb = Rc::clone(on_action);
            caps_list = caps_list.child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(ui_rem(8.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(ui_rem(0.0))
                            .flex()
                            .flex_col()
                            .gap(ui_rem(1.0))
                            .child({
                                let mut cap_title_row = div()
                                    .flex()
                                    .items_center()
                                    .flex_wrap()
                                    .gap(ui_rem(5.0))
                                    .child(
                                        div()
                                            .text_size(ui_rem(11.5))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(ct.text)
                                            .child(i18n.msg_shared(title_key)),
                                    );
                                if !matches!(cap.risk, CapabilityRiskUi::Low) {
                                    cap_title_row = cap_title_row.child(
                                        Badge::new(i18n.msg_shared(cap.risk.label_key()), ct)
                                            .tone(cap.risk.tone())
                                            .size(ControlSize::Xs),
                                    );
                                }
                                cap_title_row
                            })
                            .child(
                                div()
                                    .text_size(ui_rem(10.5))
                                    .text_color(muted_fg)
                                    .child(i18n.msg_shared(desc_key)),
                            ),
                    )
                    .child(
                        div().flex_shrink_0().child(
                            Switch::new(
                                ("ext-modal-cap-toggle", u64::from(cap_bit)),
                                cap.granted,
                                ct,
                            )
                            .size(ControlSize::Sm)
                            .disabled(exiting)
                            .motion(motion)
                            .on_toggle(move |window, cx| {
                                toggle_cb(
                                    CorePluginsAction::Browser(
                                        PluginBrowserAction::ToggleModalCapability(cap_bit),
                                    ),
                                    window,
                                    cx,
                                );
                            }),
                        ),
                    ),
            );
        }
    }

    if !pending.allowed_domains.is_empty() {
        caps_list = caps_list.child(div().text_size(ui_rem(10.5)).text_color(muted_fg).child(
            format!(
                "{} {}",
                i18n.msg(ExternalPluginKey::ExtPluginsAllowedDomains),
                pending.allowed_domains.join(", ")
            ),
        ));
    }
    if !pending.allowed_paths.is_empty() {
        caps_list = caps_list.child(div().text_size(ui_rem(10.5)).text_color(muted_fg).child(
            format!(
                "{} {}",
                i18n.msg(ExternalPluginKey::ExtPluginsAllowedPaths),
                pending.allowed_paths.join(", ")
            ),
        ));
    }

    let caps_card = Card::new(ct)
        .padding(10.0)
        .motion(motion)
        .child(caps_list.smooth_scroll());
    let caps_section = if props.focused_a11y_node == Some(A11Y_NODE_PLUGIN_PERM_LIST) {
        div()
            .w_full()
            .rounded(ui_rem(ct.radius_md))
            .border_2()
            .border_color(ct.accent)
            .child(caps_card)
    } else {
        div().w_full().child(caps_card)
    };
    body = body.child(caps_section);

    let cancel_cb = Rc::clone(on_action);
    let approve_cb = Rc::clone(on_action);
    let dismiss_cb = Rc::clone(on_action);

    let cancel_label = i18n.msg_shared(ExternalPluginKey::ExtPermModalCancel);
    let approve_label = if pending.is_update {
        i18n.msg_shared(ExternalPluginKey::ExtPermModalApproveUpdate)
    } else {
        i18n.msg_shared(ExternalPluginKey::ExtPermModalApproveInstall)
    };
    let modal_title = if pending.is_update {
        i18n.msg_shared(ExternalPluginKey::ExtPermModalTitleUpdate)
    } else {
        i18n.msg_shared(ExternalPluginKey::ExtPermModalTitleInstall)
    };

    let footer = div()
        .w_full()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .justify_end()
        .gap(ui_rem(8.0))
        .child(
            div().flex_shrink_0().child(
                Button::new("ext-perm-modal-cancel", cancel_label.clone(), ct)
                    .variant(ButtonVariant::Secondary)
                    .size(ControlSize::Sm)
                    .a11y_label(cancel_label)
                    .focus_ring(props.focused_a11y_node == Some(A11Y_NODE_PLUGIN_PERM_CANCEL))
                    .disabled(exiting)
                    .motion(motion)
                    .on_click(move |window, cx| {
                        cancel_cb(
                            CorePluginsAction::Browser(PluginBrowserAction::CancelApproval),
                            window,
                            cx,
                        );
                    }),
            ),
        )
        .child(
            div().flex_shrink_0().child(
                Button::new("ext-perm-modal-approve", approve_label.clone(), ct)
                    .variant(ButtonVariant::Primary)
                    .size(ControlSize::Sm)
                    .icon(IconName::ShieldCheck)
                    .a11y_label(approve_label)
                    .focus_ring(props.focused_a11y_node == Some(A11Y_NODE_PLUGIN_PERM_APPROVE))
                    .disabled(!can_approve)
                    .motion(motion)
                    .on_click(move |window, cx| {
                        approve_cb(
                            CorePluginsAction::Browser(PluginBrowserAction::ConfirmApproval),
                            window,
                            cx,
                        );
                    }),
            ),
        );

    let modal = Modal::new("pawsh-plugin-permission-modal", ct)
        .width(560.0)
        .max_height(560.0)
        .scrollable(true)
        .title(modal_title.clone())
        .a11y_label(modal_title)
        .icon(IconName::ShieldCheck)
        .close_icon(IconName::Close)
        .presence(phase, progress)
        .motion(motion)
        .on_dismiss(move |window, cx| {
            dismiss_cb(
                CorePluginsAction::Browser(PluginBrowserAction::CancelApproval),
                window,
                cx,
            );
        })
        .footer(footer)
        .child(body);

    let mut layer = div()
        .id("pawsh-plugin-permission-layer")
        .absolute()
        .inset_0()
        .child(modal);
    if !exiting {
        layer = layer.on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation());
    }
    layer.into_any_element()
}
