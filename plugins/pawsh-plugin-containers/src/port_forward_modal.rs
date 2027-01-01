//! GPUI modal and sidebar panel renderers for published container ports and managed
//! `kubectl port-forward` tunnels.

use crate::OVERLAY_PORT_FORWARD;
use crate::actions::ManagedTarget;
use crate::i18n::ContainersKey;
use crate::port_forward::{
    PortForwardEntry, PortForwardField, PortForwardModalState, PortForwardState, PublishedPort,
};
use crate::ui_plugin::{ACTIONS, ContainersUiMsg};
use gpui_kit::{AnyElement, FontWeight, IntoElement, ParentElement, Styled, div};
use pawsh_core::{CoreKey, I18nSnapshot};
use pawsh_ui::components::{
    Banner, Button, ButtonVariant, Card, ControlSize, EmptyState, IconButton, Modal, SectionHeader,
    StatusDot, Tone,
};
use pawsh_ui::i18n::I18nUiExt;
use pawsh_ui::motion::MotionPolicy;
use pawsh_ui::{HostActionSink, ICON_SM, IconName, ResolvedTheme, WorkspaceRenderView, ui_rem};
use std::rc::Rc;

/// Renders the Published Ports (OCI) or Managed `kubectl port-forward` (Kubernetes) modal.
pub fn render_port_forward_modal(
    state: &PortForwardModalState,
    tunnels: &[PortForwardEntry],
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let motion = view.effective_motion();
    let muted_ink = if ct.high_contrast {
        ct.text
    } else {
        ct.text_muted
    };

    let dismiss_sink = Rc::clone(sink);
    let close_sink = Rc::clone(sink);

    let title = match &state.target {
        ManagedTarget::Oci { .. } => view.fmt(ContainersKey::ports_modal_title(
            state.target.display_name(),
        )),
        ManagedTarget::KubePod { .. } => view.fmt(ContainersKey::port_forward_title(
            state.target.display_name(),
        )),
    };

    let footer = div().w_full().flex().items_center().justify_end().child(
        Button::new("containers-pf-close", view.msg(CoreKey::CommonClose), ct)
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Sm)
            .motion(motion)
            .on_click(move |w, cx| {
                close_sink(
                    ACTIONS.message(ContainersUiMsg::ClosePortForwardModal),
                    w,
                    cx,
                );
            }),
    );

    let mut modal = Modal::new(OVERLAY_PORT_FORWARD, ct)
        .width(560.0)
        .max_height(560.0)
        .scrollable(true)
        .icon(if state.target.is_kube_pod() {
            IconName::Route
        } else {
            IconName::Globe
        })
        .title(title.clone())
        .a11y_label(title)
        .close_icon(IconName::Close)
        .close_tooltip(view.msg(CoreKey::CommonClose))
        .motion(motion)
        .on_dismiss(move |w, cx| {
            dismiss_sink(
                ACTIONS.message(ContainersUiMsg::ClosePortForwardModal),
                w,
                cx,
            );
        })
        .footer(footer);

    match &state.target {
        ManagedTarget::Oci { .. } => {
            modal = modal.child(SectionHeader::new(
                view.msg(ContainersKey::PortsPublishedHeader),
                ct,
            ));
            if state.published_ports.is_empty() {
                modal = modal.child(
                    EmptyState::new(view.msg(ContainersKey::PortsEmpty), ct)
                        .icon(IconName::Globe)
                        .motion(motion),
                );
            } else {
                for (idx, port) in state.published_ports.iter().enumerate() {
                    modal =
                        modal.child(render_published_port_card(port, idx, muted_ink, view, sink));
                }
            }
        }
        ManagedTarget::KubePod {
            context,
            namespace,
            pod,
        } => {
            if state.source.is_remote() {
                modal = modal.child(
                    Banner::new(
                        "k8s-pf-remote-warn",
                        view.msg(ContainersKey::PortForwardRemoteUnsupported),
                        ct,
                    )
                    .tone(Tone::Warning)
                    .icon(IconName::AlertTriangle)
                    .motion(motion),
                );
            } else {
                if let Some(err) = state.validation_error.as_deref() {
                    modal = modal.child(
                        Banner::new("k8s-pf-validation-err", err.to_string(), ct)
                            .tone(Tone::Danger)
                            .icon(IconName::AlertCircle)
                            .motion(motion),
                    );
                }
                modal = modal.child(render_kube_forward_form(state, muted_ink, view, sink));
            }

            let pod_tunnels: Vec<&PortForwardEntry> = tunnels
                .iter()
                .filter(|t| t.context == *context && t.namespace == *namespace && t.pod == *pod)
                .collect();

            modal = modal.child(
                SectionHeader::new(view.msg(ContainersKey::PortForwardActiveHeader), ct)
                    .trailing(pod_tunnels.len().to_string()),
            );

            if pod_tunnels.is_empty() {
                modal = modal.child(
                    div()
                        .px(ui_rem(4.0))
                        .text_size(ui_rem(11.5))
                        .text_color(muted_ink)
                        .child(view.msg(ContainersKey::PortForwardNoActive)),
                );
            } else {
                for entry in pod_tunnels {
                    modal = modal.child(render_kube_tunnel_card(entry, view, sink));
                }
            }
        }
    }

    modal.into_any_element()
}

/// Renders the compact active `kubectl port-forward` summary panel inside the sidebar.
pub fn render_active_port_forwards_panel(
    entries: &[PortForwardEntry],
    view: &WorkspaceRenderView<'_>,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    render_active_port_forwards_panel_with_i18n(
        entries,
        view.i18n.as_ref(),
        view.density().card_pad,
        theme,
        motion,
        sink,
    )
}

/// Renders the compact active `kubectl port-forward` summary panel using owned theme/i18n handles
/// (callable inside `'static` virtualized list render closures).
pub(crate) fn render_active_port_forwards_panel_with_i18n(
    entries: &[PortForwardEntry],
    i18n: &I18nSnapshot,
    card_pad: f32,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &theme.components;
    let stop_all_sink = Rc::clone(sink);

    let mut body = div().w_full().flex().flex_col().gap(ui_rem(6.0)).child(
        div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(ui_rem(6.0))
            .child(
                SectionHeader::new(
                    I18nUiExt::msg(i18n, ContainersKey::SidebarActiveForwardsTitle),
                    ct,
                )
                .trailing(entries.len().to_string()),
            )
            .child(
                Button::new(
                    "containers-pf-stop-all",
                    I18nUiExt::msg(i18n, ContainersKey::SidebarStopAllForwards),
                    ct,
                )
                .variant(ButtonVariant::Ghost)
                .size(ControlSize::Xs)
                .motion(motion)
                .on_click(move |w, cx| {
                    stop_all_sink(ACTIONS.message(ContainersUiMsg::StopAllPortForwards), w, cx);
                }),
            ),
    );

    for entry in entries {
        let tone = match &entry.state {
            PortForwardState::Starting => Tone::Warning,
            PortForwardState::Active { .. } => Tone::Success,
            PortForwardState::Failed { .. } => Tone::Danger,
            PortForwardState::Stopped => Tone::Neutral,
        };
        let is_active = matches!(entry.state, PortForwardState::Active { .. });
        let url = entry.browser_url();
        let (url_copy, url_open) = (url.clone(), url);
        let id = entry.id;
        let id_key = usize::try_from(id).unwrap_or(0);
        let (copy_sink, open_sink, stop_sink) = (Rc::clone(sink), Rc::clone(sink), Rc::clone(sink));

        body = body.child(
            div()
                .w_full()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(ui_rem(4.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(ui_rem(5.0))
                        .child(StatusDot::from_tone(tone, ct).size(6.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(ui_rem(10.5))
                                .text_color(theme.text)
                                .truncate()
                                .child(format!(
                                    "{} · :{}->{}",
                                    entry.pod,
                                    entry.effective_local_port(),
                                    entry.remote_port
                                )),
                        ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(ui_rem(2.0))
                        .child(
                            IconButton::new(("sb-pf-copy", id_key), IconName::Copy, ct)
                                .variant(ButtonVariant::Ghost)
                                .box_size(18.0)
                                .icon_size(11.0)
                                .disabled(!is_active)
                                .tooltip(I18nUiExt::msg(i18n, ContainersKey::ActionCopyUrl))
                                .motion(motion)
                                .on_click(move |w, cx| {
                                    copy_sink(
                                        ACTIONS.message(ContainersUiMsg::CopyText {
                                            text: url_copy.clone(),
                                            label: url_copy.clone(),
                                        }),
                                        w,
                                        cx,
                                    );
                                }),
                        )
                        .child(
                            IconButton::new(("sb-pf-open", id_key), IconName::ExternalLink, ct)
                                .variant(ButtonVariant::Ghost)
                                .box_size(18.0)
                                .icon_size(11.0)
                                .disabled(!is_active)
                                .tooltip(I18nUiExt::msg(i18n, ContainersKey::ActionOpenBrowser))
                                .motion(motion)
                                .on_click(move |w, cx| {
                                    open_sink(
                                        ACTIONS.message(ContainersUiMsg::OpenExternalUrl(
                                            url_open.clone(),
                                        )),
                                        w,
                                        cx,
                                    );
                                }),
                        )
                        .child(
                            IconButton::new(("sb-pf-stop", id_key), IconName::Close, ct)
                                .variant(ButtonVariant::Ghost)
                                .box_size(18.0)
                                .icon_size(11.0)
                                .tooltip(I18nUiExt::msg(i18n, ContainersKey::ActionStopForward))
                                .motion(motion)
                                .on_click(move |w, cx| {
                                    stop_sink(
                                        ACTIONS.message(ContainersUiMsg::StopKubePortForward(id)),
                                        w,
                                        cx,
                                    );
                                }),
                        ),
                ),
        );
    }

    div()
        .px(ui_rem(8.0))
        .child(Card::new(ct).padding(card_pad).motion(motion).child(body))
        .into_any_element()
}

fn render_published_port_card(
    port: &PublishedPort,
    idx: usize,
    muted_ink: gpui_kit::Hsla,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let dm = view.density();
    let motion = view.effective_motion();
    let url = port.browser_url();
    let addr = port.address();
    let (copy_addr_sink, copy_url_sink, open_sink) =
        (Rc::clone(sink), Rc::clone(sink), Rc::clone(sink));
    let (url_copy, url_open, addr_copy) = (url.clone(), url.clone(), addr);

    Card::new(ct)
        .padding(dm.card_pad)
        .motion(motion)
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
                        .min_w(ui_rem(0.0))
                        .flex()
                        .flex_col()
                        .gap(ui_rem(2.0))
                        .child(
                            div()
                                .text_size(ui_rem(12.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(ct.text)
                                .child(port.display_mapping()),
                        )
                        .child(
                            div()
                                .text_size(ui_rem(11.0))
                                .text_color(muted_ink)
                                .child(url),
                        ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(ui_rem(4.0))
                        .child(
                            Button::new(
                                ("ctr-port-copy-addr", idx),
                                view.msg(ContainersKey::ActionCopyAddress),
                                ct,
                            )
                            .variant(ButtonVariant::Ghost)
                            .size(ControlSize::Xs)
                            .icon(IconName::Copy)
                            .motion(motion)
                            .on_click(move |w, cx| {
                                copy_addr_sink(
                                    ACTIONS.message(ContainersUiMsg::CopyText {
                                        text: addr_copy.clone(),
                                        label: addr_copy.clone(),
                                    }),
                                    w,
                                    cx,
                                );
                            }),
                        )
                        .child(
                            Button::new(
                                ("ctr-port-copy-url", idx),
                                view.msg(ContainersKey::ActionCopyUrl),
                                ct,
                            )
                            .variant(ButtonVariant::Subtle)
                            .size(ControlSize::Xs)
                            .icon(IconName::Copy)
                            .motion(motion)
                            .on_click(move |w, cx| {
                                copy_url_sink(
                                    ACTIONS.message(ContainersUiMsg::CopyText {
                                        text: url_copy.clone(),
                                        label: url_copy.clone(),
                                    }),
                                    w,
                                    cx,
                                );
                            }),
                        )
                        .child(
                            Button::new(
                                ("ctr-port-open", idx),
                                view.msg(ContainersKey::ActionOpenBrowser),
                                ct,
                            )
                            .variant(ButtonVariant::Primary)
                            .size(ControlSize::Xs)
                            .icon(IconName::ExternalLink)
                            .disabled(!port.is_tcp())
                            .motion(motion)
                            .on_click(move |w, cx| {
                                open_sink(
                                    ACTIONS.message(ContainersUiMsg::OpenExternalUrl(
                                        url_open.clone(),
                                    )),
                                    w,
                                    cx,
                                );
                            }),
                        ),
                ),
        )
        .into_any_element()
}

fn render_port_input_field(
    state: &PortForwardModalState,
    field: PortForwardField,
    muted_ink: gpui_kit::Hsla,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let motion = view.effective_motion();
    let (id, label_key, placeholder_key, edit) = match field {
        PortForwardField::LocalPort => (
            "k8s-pf-local-port",
            ContainersKey::PortForwardLocalPort,
            ContainersKey::PortForwardLocalPlaceholder,
            &state.local_port,
        ),
        PortForwardField::RemotePort | PortForwardField::None => (
            "k8s-pf-remote-port",
            ContainersKey::PortForwardRemotePort,
            ContainersKey::PortForwardRemotePlaceholder,
            &state.remote_port,
        ),
    };
    let focus_sink = Rc::clone(sink);
    let sel_sink = Rc::clone(sink);

    div()
        .flex_1()
        .min_w(ui_rem(0.0))
        .flex()
        .flex_col()
        .gap(ui_rem(4.0))
        .child(
            div()
                .text_size(ui_rem(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(muted_ink)
                .child(view.msg(label_key)),
        )
        .child(
            pawsh_ui::components::TextInput::from_state(id, edit, ct)
                .placeholder(view.msg(placeholder_key))
                .focused(state.focused_field == field)
                .monospace(true)
                .size(ControlSize::Sm)
                .motion(motion)
                .on_focus(move |w, cx| {
                    focus_sink(
                        ACTIONS.message(ContainersUiMsg::FocusPortForwardField(field)),
                        w,
                        cx,
                    );
                })
                .on_selection_change(move |anchor, cursor, w, cx| {
                    sel_sink(
                        ACTIONS.message(ContainersUiMsg::SetPortForwardFieldSelection {
                            field,
                            anchor,
                            cursor,
                        }),
                        w,
                        cx,
                    );
                }),
        )
        .into_any_element()
}

fn render_kube_forward_form(
    state: &PortForwardModalState,
    muted_ink: gpui_kit::Hsla,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let dm = view.density();
    let motion = view.effective_motion();
    let start_sink = Rc::clone(sink);

    Card::new(ct)
        .padding(dm.card_pad)
        .gap(dm.row_gap_stacked)
        .motion(motion)
        .child(SectionHeader::new(
            view.msg(ContainersKey::PortForwardNewHeader),
            ct,
        ))
        .child(
            div()
                .w_full()
                .flex()
                .flex_row()
                .items_end()
                .gap(ui_rem(8.0))
                .child(render_port_input_field(
                    state,
                    PortForwardField::LocalPort,
                    muted_ink,
                    view,
                    sink,
                ))
                .child(render_port_input_field(
                    state,
                    PortForwardField::RemotePort,
                    muted_ink,
                    view,
                    sink,
                ))
                .child(
                    Button::new(
                        "k8s-pf-start",
                        view.msg(ContainersKey::ActionStartForward),
                        ct,
                    )
                    .variant(ButtonVariant::Primary)
                    .size(ControlSize::Sm)
                    .icon(IconName::Play)
                    .motion(motion)
                    .on_click(move |w, cx| {
                        start_sink(
                            ACTIONS.message(ContainersUiMsg::StartKubePortForward),
                            w,
                            cx,
                        );
                    }),
                ),
        )
        .into_any_element()
}

fn render_kube_tunnel_card(
    entry: &PortForwardEntry,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let dm = view.density();
    let motion = view.effective_motion();
    let (tone, state_key, err_detail) = match &entry.state {
        PortForwardState::Starting => {
            (Tone::Warning, ContainersKey::PortForwardStateStarting, None)
        }
        PortForwardState::Active { .. } => {
            (Tone::Success, ContainersKey::PortForwardStateActive, None)
        }
        PortForwardState::Failed { error } => (
            Tone::Danger,
            ContainersKey::PortForwardStateFailed,
            Some(error.as_str()),
        ),
        PortForwardState::Stopped => (Tone::Neutral, ContainersKey::PortForwardStateStopped, None),
    };
    let url = entry.browser_url();
    let (url_copy, url_open) = (url.clone(), url);
    let id = entry.id;
    let id_key = usize::try_from(id).unwrap_or(0);
    let is_active = matches!(entry.state, PortForwardState::Active { .. });
    let (copy_sink, open_sink, stop_sink) = (Rc::clone(sink), Rc::clone(sink), Rc::clone(sink));

    let mut card_inner = div().w_full().flex().flex_col().gap(ui_rem(4.0)).child(
        div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(ui_rem(6.0))
            .child(
                div()
                    .flex_1()
                    .min_w(ui_rem(0.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(ui_rem(6.0))
                    .child(StatusDot::from_tone(tone, ct).size(6.5))
                    .child(
                        div()
                            .text_size(ui_rem(12.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(ct.text)
                            .child(format!(
                                "{} -> {}",
                                entry.local_endpoint(),
                                entry.remote_port
                            )),
                    )
                    .child(
                        div()
                            .text_size(ui_rem(11.0))
                            .text_color(if tone == Tone::Neutral {
                                view.theme.text_muted
                            } else {
                                ct.tone_colors(tone).1
                            })
                            .child(view.msg(state_key)),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(ui_rem(4.0))
                    .child(
                        IconButton::new(("k8s-pf-copy", id_key), IconName::Copy, ct)
                            .variant(ButtonVariant::Ghost)
                            .size(ControlSize::Xs)
                            .icon_size(ICON_SM)
                            .disabled(!is_active)
                            .tooltip(view.msg(ContainersKey::ActionCopyUrl))
                            .motion(motion)
                            .on_click(move |w, cx| {
                                copy_sink(
                                    ACTIONS.message(ContainersUiMsg::CopyText {
                                        text: url_copy.clone(),
                                        label: url_copy.clone(),
                                    }),
                                    w,
                                    cx,
                                );
                            }),
                    )
                    .child(
                        IconButton::new(("k8s-pf-open", id_key), IconName::ExternalLink, ct)
                            .variant(ButtonVariant::Ghost)
                            .size(ControlSize::Xs)
                            .icon_size(ICON_SM)
                            .disabled(!is_active)
                            .tooltip(view.msg(ContainersKey::ActionOpenBrowser))
                            .motion(motion)
                            .on_click(move |w, cx| {
                                open_sink(
                                    ACTIONS.message(ContainersUiMsg::OpenExternalUrl(
                                        url_open.clone(),
                                    )),
                                    w,
                                    cx,
                                );
                            }),
                    )
                    .child(
                        Button::new(
                            ("k8s-pf-stop", id_key),
                            view.msg(ContainersKey::ActionStop),
                            ct,
                        )
                        .variant(ButtonVariant::DangerOutline)
                        .size(ControlSize::Xs)
                        .icon(IconName::Square)
                        .motion(motion)
                        .on_click(move |w, cx| {
                            stop_sink(
                                ACTIONS.message(ContainersUiMsg::StopKubePortForward(id)),
                                w,
                                cx,
                            );
                        }),
                    ),
            ),
    );

    if let Some(err_txt) = err_detail {
        card_inner = card_inner.child(
            div()
                .text_size(ui_rem(11.0))
                .text_color(ct.danger)
                .child(err_txt.to_string()),
        );
    }

    Card::new(ct)
        .padding(dm.card_pad)
        .motion(motion)
        .child(card_inner)
        .into_any_element()
}
