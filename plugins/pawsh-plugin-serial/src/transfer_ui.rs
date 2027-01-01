//! Modular GPUI rendering and async native file-picker helpers for Serial XMODEM /
//! XMODEM-1K / YMODEM file transfers inside `pawsh.serial`'s live bottom toolbar.

use crate::PLUGIN_ID;
use crate::i18n::SerialKey;
use crate::transport::SerialTransportControl;
use crate::ui_plugin::SerialUiMsg;
use crate::xymodem::{
    SerialReceiveTarget, SerialTransferDirection, SerialTransferOutcome, SerialTransferProgress,
    XyModemProtocol,
};
use gpui_kit::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement, PathPromptOptions,
    SharedString, Styled, div, px,
};
use pawsh_core::SessionId;
use pawsh_core::fmt::{format_bytes, format_duration_ms, format_rate};
use pawsh_plugin_api::HostAction;
use pawsh_ui::components::{
    Badge, Button, ButtonVariant, ControlSize, ProgressBar, SegmentedControl, SegmentedItem, Tone,
};
use pawsh_ui::{HostActionSink, IconName, WorkspaceRenderView, ui_rem};
use std::path::PathBuf;
use std::rc::Rc;

/// Resolves the default directory offered by native OS Save dialogs for serial downloads.
#[must_use]
pub fn default_serial_download_dir() -> PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .map_or_else(
            || PathBuf::from("."),
            |home| {
                let dl = home.join("Downloads");
                if dl.is_dir() { dl } else { home }
            },
        )
}

/// Renders the XMODEM / XMODEM-1K / YMODEM transfer control & live-progress strip embedded
/// inside the active Serial session toolbar.
///
/// Uses `DensityMetrics` (`view.theme.components.metrics`) and `ui_rem` exclusively so it
/// adapts seamlessly across Dark/Light/4 High-Contrast themes, 1.0x/1.5x scale,
/// Comfortable/Compact density, and `en` + `zh-CN` locales.
pub fn render_serial_transfer_row(
    session_id: SessionId,
    selected_protocol: XyModemProtocol,
    active_progress: Option<&SerialTransferProgress>,
    last_outcome: Option<&SerialTransferOutcome>,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let m = &ct.metrics;
    let motion = view.effective_motion();

    if let Some(prog) = active_progress {
        let cancel_sink = Rc::clone(sink);
        let dir_label = match prog.direction {
            SerialTransferDirection::Send => view.msg(SerialKey::XferDirSend),
            SerialTransferDirection::Receive => view.msg(SerialKey::XferDirReceive),
        };
        let badge_text = format!("{} · {dir_label}", prog.protocol.label());

        let (frac, bytes_label) = match prog.total_bytes {
            Some(total) if total > 0 => {
                let pct = u32::try_from(prog.bytes_transferred.saturating_mul(100) / total)
                    .unwrap_or(100)
                    .min(100);
                let scaled = (u128::from(prog.bytes_transferred).min(u128::from(total)) * 1_000)
                    / u128::from(total);
                let permille = u16::try_from(scaled).unwrap_or(1_000).min(1_000);
                let frac = f32::from(permille) / 1_000.0;
                (
                    frac,
                    format!(
                        "{} / {} ({pct}%)",
                        format_bytes(prog.bytes_transferred),
                        format_bytes(total),
                    ),
                )
            }
            Some(_) => (1.0, format_bytes(prog.bytes_transferred)),
            None => (0.5, format_bytes(prog.bytes_transferred)),
        };

        let speed_label = format_rate(prog.speed_bytes_per_sec);
        let eta_label = view.msg(SerialKey::XferEtaLabel);
        let eta_text = match prog.eta_ms {
            Some(ms) => format_duration_ms(ms),
            None => "—".to_string(),
        };
        let metrics_text = if prog.total_files > 1 {
            format!(
                "{}/{} · {bytes_label} · {speed_label} · {eta_label} {eta_text}",
                prog.file_index, prog.total_files
            )
        } else {
            format!("{bytes_label} · {speed_label} · {eta_label} {eta_text}")
        };

        let cancel_label = view.msg(SerialKey::XferCancel);
        return div()
            .id("serial-xfer-active-row")
            .w_full()
            .pt(ui_rem(m.input_gap * 0.5))
            .border_t_1()
            .border_color(ct.border_divider)
            .flex()
            .flex_col()
            .gap(ui_rem(m.input_gap * 0.75))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(ui_rem(m.input_gap))
                    .child(
                        Badge::new(badge_text, ct)
                            .tone(Tone::Accent)
                            .size(ControlSize::Xs),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(ui_rem(80.0))
                            .text_size(ui_rem(11.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(ct.text)
                            .whitespace_nowrap()
                            .truncate()
                            .child(prog.file_name.clone()),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(ui_rem(11.0))
                            .text_color(ct.text_muted)
                            .whitespace_nowrap()
                            .child(metrics_text),
                    )
                    .child(
                        Button::new("serial-xfer-cancel", cancel_label.clone(), ct)
                            .variant(ButtonVariant::Danger)
                            .size(ControlSize::Xs)
                            .a11y_label(cancel_label)
                            .motion(motion)
                            .on_click(move |w, cx| {
                                cancel_sink(
                                    HostAction::plugin_message(
                                        PLUGIN_ID,
                                        SerialUiMsg::SendControl {
                                            session_id,
                                            control: SerialTransportControl::CancelTransfer,
                                        },
                                    ),
                                    w,
                                    cx,
                                );
                            }),
                    ),
            )
            .child(
                ProgressBar::new("serial-xfer-progress-bar", frac, ct)
                    .height(4.0)
                    .tone(Tone::Accent)
                    .animated(false)
                    .motion(motion),
            )
            .into_any_element();
    }

    // Idle transfer strip: protocol selector + Send + Receive + optional last outcome pill
    let mut row = div()
        .id("serial-xfer-idle-row")
        .w_full()
        .pt(ui_rem(m.input_gap * 0.5))
        .border_t_1()
        .border_color(ct.border_divider)
        .flex()
        .flex_wrap()
        .items_center()
        .gap(ui_rem(m.input_gap));

    let protos = [
        XyModemProtocol::XmodemCrc,
        XyModemProtocol::Xmodem1k,
        XyModemProtocol::Ymodem,
    ];
    let selected_idx = match selected_protocol {
        XyModemProtocol::Xmodem1k => 1,
        XyModemProtocol::Ymodem => 2,
        XyModemProtocol::XmodemCrc | XyModemProtocol::XmodemChecksum => 0,
    };
    let proto_sink = Rc::clone(sink);
    row = row.child(
        SegmentedControl::new(
            "serial-xfer-proto-seg",
            protos
                .iter()
                .map(|p| SegmentedItem::new(p.label()))
                .collect(),
            selected_idx,
            ct,
        )
        .size(ControlSize::Xs)
        .compact()
        .motion(motion)
        .on_change(move |idx, w, cx| {
            if let Some(&proto) = protos.get(idx) {
                proto_sink(
                    HostAction::plugin_message(PLUGIN_ID, SerialUiMsg::SetTransferProtocol(proto)),
                    w,
                    cx,
                );
            }
        }),
    );

    let send_label = view.msg(SerialKey::XferBtnSend);
    let send_prompt: SharedString = view.msg(SerialKey::XferPickerSendPrompt);
    let send_sink = Rc::clone(sink);
    let send_btn = Button::new("serial-xfer-btn-send", send_label.clone(), ct)
        .variant(ButtonVariant::Subtle)
        .size(ControlSize::Xs)
        .icon(IconName::Upload)
        .a11y_label(send_label)
        .motion(motion)
        .on_click(move |window, cx| {
            let rx = cx.prompt_for_paths(PathPromptOptions {
                files: true,
                directories: false,
                multiple: selected_protocol.is_batch(),
                prompt: Some(send_prompt.clone()),
            });
            let win_handle = window.window_handle();
            let sink_async = Rc::clone(&send_sink);
            cx.spawn(async move |cx| {
                if let Ok(Ok(Some(paths))) = rx.await
                    && !paths.is_empty()
                {
                    let _ = win_handle.update(cx, |_, window, cx| {
                        sink_async(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                SerialUiMsg::SendControl {
                                    session_id,
                                    control: SerialTransportControl::StartSend {
                                        protocol: selected_protocol,
                                        paths,
                                    },
                                },
                            ),
                            window,
                            cx,
                        );
                        window.activate_window();
                    });
                }
            })
            .detach();
        });

    let recv_label = view.msg(SerialKey::XferBtnReceive);
    let recv_dir_prompt: SharedString = view.msg(SerialKey::XferPickerRecvDirPrompt);
    let recv_sink = Rc::clone(sink);
    let recv_btn = Button::new("serial-xfer-btn-recv", recv_label.clone(), ct)
        .variant(ButtonVariant::Subtle)
        .size(ControlSize::Xs)
        .icon(IconName::Download)
        .a11y_label(recv_label)
        .motion(motion)
        .on_click(move |window, cx| {
            let win_handle = window.window_handle();
            let sink_async = Rc::clone(&recv_sink);
            if selected_protocol.is_batch() {
                let rx = cx.prompt_for_paths(PathPromptOptions {
                    files: false,
                    directories: true,
                    multiple: false,
                    prompt: Some(recv_dir_prompt.clone()),
                });
                cx.spawn(async move |cx| {
                    if let Ok(Ok(Some(paths))) = rx.await
                        && let Some(dir) = paths.into_iter().next()
                    {
                        let _ = win_handle.update(cx, |_, window, cx| {
                            sink_async(
                                HostAction::plugin_message(
                                    PLUGIN_ID,
                                    SerialUiMsg::SendControl {
                                        session_id,
                                        control: SerialTransportControl::StartReceive {
                                            protocol: selected_protocol,
                                            target: SerialReceiveTarget::Directory(dir),
                                        },
                                    },
                                ),
                                window,
                                cx,
                            );
                            window.activate_window();
                        });
                    }
                })
                .detach();
            } else {
                let dir = default_serial_download_dir();
                let rx = cx.prompt_for_new_path(&dir, Some("serial_received.bin"));
                cx.spawn(async move |cx| {
                    if let Ok(Ok(Some(path))) = rx.await {
                        let _ = win_handle.update(cx, |_, window, cx| {
                            sink_async(
                                HostAction::plugin_message(
                                    PLUGIN_ID,
                                    SerialUiMsg::SendControl {
                                        session_id,
                                        control: SerialTransportControl::StartReceive {
                                            protocol: selected_protocol,
                                            target: SerialReceiveTarget::SingleFile(path),
                                        },
                                    },
                                ),
                                window,
                                cx,
                            );
                            window.activate_window();
                        });
                    }
                })
                .detach();
            }
        });

    row = row.child(send_btn).child(recv_btn);

    if let Some(outcome) = last_outcome {
        let (tone, text) = match outcome {
            SerialTransferOutcome::Completed {
                protocol,
                files,
                bytes,
                ..
            } => {
                let size_str = format_bytes(*bytes);
                (
                    Tone::Success,
                    view.fmt(SerialKey::xfer_status_completed(
                        protocol.label(),
                        *files,
                        size_str.as_str(),
                    )),
                )
            }
            SerialTransferOutcome::Cancelled { protocol, .. } => (
                Tone::Warning,
                view.fmt(SerialKey::xfer_status_cancelled(protocol.label())),
            ),
            SerialTransferOutcome::Failed {
                protocol, error, ..
            } => (
                Tone::Danger,
                view.fmt(SerialKey::xfer_status_failed(protocol.label(), error)),
            ),
        };
        let theme = view.theme;
        let outcome_color = match tone {
            Tone::Success => theme.success,
            Tone::Warning => theme.warning,
            Tone::Danger => theme.danger,
            _ => theme.text_muted,
        };
        row = row.child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .overflow_hidden()
                .text_size(ui_rem(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(outcome_color)
                .truncate()
                .child(text),
        );
    }

    row.into_any_element()
}
