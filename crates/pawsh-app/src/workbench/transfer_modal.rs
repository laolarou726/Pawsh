//! Z5 progress modal, async native file pickers (`cx.prompt_for_paths` /
//! `cx.prompt_for_new_path`), and drag-and-drop `trzsz` upload controller for in-band
//! ZMODEM and trzsz terminal file transfers (Phase 4.1).

use super::{PawshWorkbench, a11y};
use crate::i18n::WorkbenchKey;
use crate::workbench::a11y::{
    A11Y_NODE_TRANSFER_CANCEL, A11Y_NODE_TRANSFER_CHOOSE, A11Y_NODE_TRANSFER_DIALOG,
    FOCUS_SCOPE_TRANSFER_MODAL, TransferModalA11yLabels,
};
use gpui_kit::{
    AnyElement, App, Context, ExternalPaths, FontWeight, InteractiveElement, IntoElement,
    ParentElement, PathPromptOptions, Styled, Window, div, px,
};
use pawsh_components::{
    Badge, Banner, Button, ButtonVariant, ControlSize, Modal, ProgressBar, Tone,
};
use pawsh_core::fmt::{format_bytes, format_duration_ms, format_rate};
use pawsh_core::{
    I18nSnapshot, NoticeLevel, PluginId, SessionId, SessionNotice, TerminalModeFlags,
};
use pawsh_motion::{MotionPolicy, PresencePhase};
use pawsh_term::transfer::{
    DownloadTarget, TerminalTransferEvent, TransferCompletion, TransferDecision, TransferDirection,
    TransferOutcome, TransferProgress, TransferPromptRequest, TransferProtocol, TransferStage,
};
use pawsh_ui::I18nUiExt;
use pawsh_ui::a11y::A11yNodeId;
use pawsh_ui::icons::{ICON_INLINE, IconName, render_icon};
use pawsh_ui::theme_runtime::ResolvedTheme;
use pawsh_ui::ui_rem;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Maximum lifetime of pre-staged drag-and-drop upload paths before expiring if no remote
/// `trz` / `rz` handshake arrives.
const PENDING_DROP_UPLOAD_TTL: Duration = Duration::from_secs(15);

/// Live UI state backing the Z5 terminal file transfer progress modal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActiveTerminalTransferUi {
    pub session_id: SessionId,
    pub transfer_id: u64,
    pub protocol: TransferProtocol,
    pub direction: TransferDirection,
    pub stage: TransferStage,
    pub allow_directories: bool,
    pub file_name: String,
    pub file_index: usize,
    pub total_files: usize,
    pub bytes_transferred: u64,
    pub total_bytes: Option<u64>,
    pub speed_bytes_per_sec: u64,
    pub eta_ms: Option<u64>,
    pub resumed_from_bytes: u64,
    pub error: Option<String>,
}

impl ActiveTerminalTransferUi {
    /// Initializes modal state when a transfer prompt arrives.
    #[must_use]
    pub fn from_prompt(session_id: SessionId, req: &TransferPromptRequest) -> Self {
        Self {
            session_id,
            transfer_id: req.transfer_id,
            protocol: req.protocol,
            direction: req.direction,
            stage: TransferStage::AwaitingSelection,
            allow_directories: req.allow_directories,
            file_name: req.suggested_filename.clone().unwrap_or_default(),
            file_index: 0,
            total_files: 0,
            bytes_transferred: 0,
            total_bytes: req.file_size,
            speed_bytes_per_sec: 0,
            eta_ms: None,
            resumed_from_bytes: 0,
            error: None,
        }
    }

    /// Applies an incremental [`TransferProgress`] snapshot from the background worker.
    pub fn apply_progress(&mut self, prog: &TransferProgress) {
        self.protocol = prog.protocol;
        self.direction = prog.direction;
        self.stage = prog.stage;
        if !prog.file_name.is_empty() {
            self.file_name.clone_from(&prog.file_name);
        }
        self.file_index = prog.file_index;
        self.total_files = prog.total_files;
        self.bytes_transferred = prog.bytes_transferred;
        self.total_bytes = prog.total_bytes;
        self.speed_bytes_per_sec = prog.speed_bytes_per_sec;
        self.eta_ms = prog.eta_ms;
        self.resumed_from_bytes = prog.resumed_from_bytes;
        self.error.clone_from(&prog.error);
    }

    /// Returns `true` when the modal can accept dropped or freshly picked upload files.
    #[inline]
    #[must_use]
    pub fn awaiting_upload_selection(&self) -> bool {
        self.stage == TransferStage::AwaitingSelection
            && self.direction == TransferDirection::Upload
    }

    /// Returns progress fraction in `0.0..=1.0`.
    #[must_use]
    pub fn progress_fraction(&self) -> f32 {
        match self.total_bytes {
            Some(total) if total > 0 => {
                let scaled = (u128::from(self.bytes_transferred).min(u128::from(total)) * 1_000)
                    / u128::from(total);
                let permille = u16::try_from(scaled).unwrap_or(1_000).min(1_000);
                f32::from(permille) / 1_000.0
            }
            Some(_) if self.stage == TransferStage::Completed => 1.0,
            _ => 0.0,
        }
    }
}

/// Interactive actions emitted by the Z5 terminal file transfer progress modal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TransferModalAction {
    ChooseFiles,
    DropFiles(Vec<PathBuf>),
    Cancel,
}

pub type TransferModalCallback = Rc<dyn Fn(TransferModalAction, &mut Window, &mut App)>;

/// Props bundle passed to [`render_transfer_progress_modal`].
pub struct TransferModalRenderProps<'a> {
    pub transfer: &'a ActiveTerminalTransferUi,
    pub focused_a11y_node: Option<A11yNodeId>,
    pub presence: (PresencePhase, f32),
    pub i18n: &'a I18nSnapshot,
    pub theme: &'a ResolvedTheme,
    pub motion: MotionPolicy,
}

/// Resolves the default local download folder for native save dialogs (`~/Downloads` fallback `~`).
#[must_use]
pub fn default_download_dir() -> PathBuf {
    dirs::download_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Renders the Z5 terminal file transfer progress modal using `pawsh-components`,
/// `DensityMetrics`, `ui_rem`, and `pawsh_core::fmt` byte/rate/duration formatters.
pub fn render_transfer_progress_modal(
    props: &TransferModalRenderProps<'_>,
    on_action: &TransferModalCallback,
) -> AnyElement {
    let comp = &props.theme.components;
    let m = &comp.metrics;
    let t = props.transfer;
    let i18n = props.i18n;
    let exiting = props.presence.0 == PresencePhase::Exiting;

    let (title, subtitle, dir_badge, icon_name) = match t.direction {
        TransferDirection::Upload => (
            i18n.msg_shared(WorkbenchKey::TransferTitleUpload),
            i18n.msg_shared(WorkbenchKey::TransferSubtitleUpload),
            i18n.msg_shared(WorkbenchKey::TransferBadgeUpload),
            IconName::Upload,
        ),
        TransferDirection::Download => (
            i18n.msg_shared(WorkbenchKey::TransferTitleDownload),
            i18n.msg_shared(WorkbenchKey::TransferSubtitleDownload),
            i18n.msg_shared(WorkbenchKey::TransferBadgeDownload),
            IconName::Download,
        ),
    };

    // Header badge strip: Protocol + Direction + optional Resumed + optional File index
    let mut badges = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(ui_rem(m.input_gap))
        .child(
            Badge::new(t.protocol.badge_label(), comp)
                .tone(Tone::Accent)
                .size(ControlSize::Xs),
        )
        .child(
            Badge::new(dir_badge, comp)
                .tone(Tone::Neutral)
                .size(ControlSize::Xs),
        );

    if t.resumed_from_bytes > 0 {
        badges = badges.child(
            Badge::new(i18n.msg_shared(WorkbenchKey::TransferBadgeResumed), comp)
                .tone(Tone::Success)
                .size(ControlSize::Xs),
        );
    }
    if t.total_files > 1 && t.file_index > 0 {
        badges = badges.child(
            Badge::new(
                i18n.fmt_shared(WorkbenchKey::transfer_file_count(
                    t.file_index,
                    t.total_files,
                )),
                comp,
            )
            .tone(Tone::Neutral)
            .size(ControlSize::Xs),
        );
    }

    // Active filename + stage line
    let stage_text = match t.stage {
        TransferStage::AwaitingSelection => i18n.msg_shared(WorkbenchKey::TransferStageSelecting),
        TransferStage::Negotiating => i18n.msg_shared(WorkbenchKey::TransferStageNegotiating),
        TransferStage::Transferring
        | TransferStage::Completed
        | TransferStage::Cancelled
        | TransferStage::Failed => i18n.msg_shared(WorkbenchKey::TransferStageTransferring),
    };
    let display_file = if t.file_name.is_empty() {
        stage_text
    } else {
        t.file_name.clone().into()
    };

    let frac = t.progress_fraction();
    let pct = match t.total_bytes {
        Some(total) if total > 0 => u32::try_from(t.bytes_transferred.saturating_mul(100) / total)
            .unwrap_or(100)
            .min(100),
        Some(_) if t.stage == TransferStage::Completed => 100,
        _ => 0,
    };

    let transferred_text = match t.total_bytes {
        Some(total) => format!(
            "{} / {}",
            format_bytes(t.bytes_transferred),
            format_bytes(total)
        ),
        None => format_bytes(t.bytes_transferred),
    };
    let speed_text = format_rate(t.speed_bytes_per_sec);
    let eta_text = match t.eta_ms {
        Some(ms) => format_duration_ms(ms),
        None => i18n.msg(WorkbenchKey::TransferEtaUnknown).to_string(),
    };

    let metric_card = |label: gpui_kit::SharedString, value: String| {
        div()
            .flex_1()
            .min_w(ui_rem(108.0))
            .px(ui_rem(m.row_pad_x * 0.75))
            .py(ui_rem(m.row_pad_y))
            .rounded(px(m.radius_sm))
            .bg(props.theme.control_bg)
            .border_1()
            .border_color(props.theme.subtle_border)
            .flex()
            .flex_col()
            .gap(ui_rem(2.0))
            .child(
                div()
                    .text_size(ui_rem(10.5))
                    .text_color(props.theme.text_muted)
                    .whitespace_nowrap()
                    .truncate()
                    .child(label),
            )
            .child(
                div()
                    .text_size(ui_rem(12.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(props.theme.text)
                    .whitespace_nowrap()
                    .truncate()
                    .child(value),
            )
    };

    let progress_card = div()
        .w_full()
        .p(ui_rem(m.card_pad))
        .rounded(px(m.radius_md))
        .bg(props.theme.control_bg)
        .border_1()
        .border_color(props.theme.subtle_border)
        .flex()
        .flex_col()
        .gap(ui_rem(m.modal_body_gap * 0.75))
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .gap(ui_rem(m.input_gap))
                .child(render_icon(
                    if t.allow_directories && t.stage == TransferStage::AwaitingSelection {
                        IconName::Folder
                    } else {
                        IconName::File
                    },
                    ICON_INLINE,
                    props.theme.accent,
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .text_size(ui_rem(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(props.theme.text)
                        .whitespace_nowrap()
                        .truncate()
                        .child(display_file),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(ui_rem(11.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(props.theme.accent)
                        .whitespace_nowrap()
                        .child(format!("{pct}%")),
                ),
        )
        .child(
            ProgressBar::new("transfer-modal-progress-bar", frac, comp)
                .height(6.0)
                .tone(Tone::Accent)
                .animated(false)
                .motion(props.motion),
        );

    let metrics_row = div()
        .w_full()
        .flex()
        .flex_wrap()
        .gap(ui_rem(m.input_gap))
        .child(metric_card(
            i18n.msg_shared(WorkbenchKey::TransferMetricTransferred),
            transferred_text,
        ))
        .child(metric_card(
            i18n.msg_shared(WorkbenchKey::TransferMetricSpeed),
            speed_text,
        ))
        .child(metric_card(
            i18n.msg_shared(WorkbenchKey::TransferMetricEta),
            eta_text,
        ));

    let mut body = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(m.modal_body_gap))
        .child(badges)
        .child(progress_card)
        .child(metrics_row);

    // Interactive drag-and-drop upload target zone when awaiting upload file selection
    if t.awaiting_upload_selection() {
        let drop_cb = Rc::clone(on_action);
        let drop_zone = div()
            .id("transfer-modal-drop-zone")
            .w_full()
            .px(ui_rem(m.card_pad))
            .py(ui_rem(m.card_pad))
            .rounded(px(m.radius_md))
            .bg(props.theme.control_bg)
            .border_1()
            .border_color(props.theme.accent)
            .flex()
            .items_center()
            .gap(ui_rem(m.row_gap_h))
            .can_drop(|value, _, _| value.is::<ExternalPaths>())
            .on_drop::<ExternalPaths>(move |paths, window, cx| {
                let dropped: Vec<PathBuf> = paths.paths().to_vec();
                if !dropped.is_empty() {
                    drop_cb(TransferModalAction::DropFiles(dropped), window, cx);
                }
            })
            .child(render_icon(
                IconName::Upload,
                ICON_INLINE,
                props.theme.accent,
            ))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .text_size(ui_rem(11.5))
                    .text_color(props.theme.text_muted)
                    .child(i18n.msg_shared(WorkbenchKey::TransferDropHint)),
            );
        body = body.child(drop_zone);
    }

    if let Some(ref err) = t.error {
        body = body.child(
            Banner::new("transfer-modal-error", err.clone(), comp)
                .tone(Tone::Danger)
                .motion(props.motion),
        );
    }

    let cancel_label = i18n.msg_shared(WorkbenchKey::TransferCancel);
    let cb_cancel = Rc::clone(on_action);
    let cb_dismiss = Rc::clone(on_action);

    let mut footer = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_end()
        .gap(ui_rem(m.input_gap));

    if t.awaiting_upload_selection() {
        let choose_label = i18n.msg_shared(WorkbenchKey::TransferChooseFiles);
        let cb_choose = Rc::clone(on_action);
        footer = footer.child(
            Button::new("transfer-modal-choose", choose_label.clone(), comp)
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Sm)
                .icon(IconName::FolderOpen)
                .a11y_label(choose_label)
                .focus_ring(props.focused_a11y_node == Some(A11Y_NODE_TRANSFER_CHOOSE))
                .disabled(exiting)
                .motion(props.motion)
                .on_click(move |window, cx| {
                    cb_choose(TransferModalAction::ChooseFiles, window, cx);
                }),
        );
    }

    footer = footer.child(
        Button::new("transfer-modal-cancel", cancel_label.clone(), comp)
            .variant(ButtonVariant::Danger)
            .size(ControlSize::Sm)
            .a11y_label(cancel_label.clone())
            .focus_ring(props.focused_a11y_node == Some(A11Y_NODE_TRANSFER_CANCEL))
            .disabled(exiting)
            .motion(props.motion)
            .on_click(move |window, cx| {
                cb_cancel(TransferModalAction::Cancel, window, cx);
            }),
    );

    Modal::new("transfer-progress-modal", comp)
        .title(title.clone())
        .a11y_label(title)
        .subtitle(subtitle)
        .icon(icon_name)
        .close_icon(IconName::Close)
        .close_tooltip(cancel_label)
        .width(480.0)
        .max_height(460.0)
        .scrollable(true)
        .presence(props.presence.0, props.presence.1)
        .motion(props.motion)
        .on_dismiss(move |window, cx| {
            cb_dismiss(TransferModalAction::Cancel, window, cx);
        })
        .footer(footer)
        .child(body)
        .into_any_element()
}

// ---------------------------------------------------------------------------
// PawshWorkbench Controller Methods for In-Band ZMODEM & trzsz Transfers
// ---------------------------------------------------------------------------

impl PawshWorkbench {
    pub(super) fn make_transfer_modal_callback(cx: &mut Context<Self>) -> TransferModalCallback {
        let weak = cx.weak_entity();
        Rc::new(move |action, window, cx| {
            let _ = weak.update(cx, |wb, cx| {
                wb.handle_transfer_modal_action(action, window, cx);
            });
        })
    }

    /// Processes a [`TerminalTransferEvent`] emitted by `pawsh-term`'s background session worker.
    pub(super) fn handle_terminal_transfer_event(
        &mut self,
        session_id: SessionId,
        ev: TerminalTransferEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match ev {
            TerminalTransferEvent::PromptRequired(req) => {
                // Consume pre-staged drag-and-drop paths immediately when uploading!
                if req.direction == TransferDirection::Upload
                    && let Some((paths, staged_at)) =
                        self.sessions.pending_drop_upload.remove(&session_id)
                    && staged_at.elapsed() <= PENDING_DROP_UPLOAD_TTL
                    && !paths.is_empty()
                {
                    let mut ui = ActiveTerminalTransferUi::from_prompt(session_id, &req);
                    ui.stage = TransferStage::Negotiating;
                    self.present_transfer_modal(ui, cx);
                    if let Some(worker) = self.sessions.manager.get(session_id) {
                        let _ = worker.respond_transfer_decision(
                            req.transfer_id,
                            TransferDecision::AcceptUpload(paths),
                        );
                    }
                    return;
                }

                let ui = ActiveTerminalTransferUi::from_prompt(session_id, &req);
                self.present_transfer_modal(ui, cx);
                self.open_transfer_native_picker(session_id, &req, window, cx);
            }
            TerminalTransferEvent::Progress(prog) => {
                if let Some(active) = self.sessions.active_transfer.as_mut()
                    && active.session_id == session_id
                    && active.transfer_id == prog.transfer_id
                {
                    let was_selecting = active.awaiting_upload_selection();
                    active.apply_progress(&prog);
                    if was_selecting != active.awaiting_upload_selection() {
                        self.sync_transfer_modal_a11y_entries();
                    }
                    cx.notify();
                } else {
                    let ui = ActiveTerminalTransferUi {
                        session_id,
                        transfer_id: prog.transfer_id,
                        protocol: prog.protocol,
                        direction: prog.direction,
                        stage: prog.stage,
                        allow_directories: false,
                        file_name: prog.file_name,
                        file_index: prog.file_index,
                        total_files: prog.total_files,
                        bytes_transferred: prog.bytes_transferred,
                        total_bytes: prog.total_bytes,
                        speed_bytes_per_sec: prog.speed_bytes_per_sec,
                        eta_ms: prog.eta_ms,
                        resumed_from_bytes: prog.resumed_from_bytes,
                        error: prog.error,
                    };
                    self.present_transfer_modal(ui, cx);
                }
            }
            TerminalTransferEvent::Finished(comp) => {
                self.finish_transfer_modal(session_id, &comp, cx);
            }
        }
    }

    fn present_transfer_modal(&mut self, ui: ActiveTerminalTransferUi, cx: &mut Context<Self>) {
        let show_choose = ui.awaiting_upload_selection();
        let i18n = self.i18n_snapshot();
        let title_str = match ui.direction {
            TransferDirection::Upload => i18n.msg(WorkbenchKey::TransferTitleUpload),
            TransferDirection::Download => i18n.msg(WorkbenchKey::TransferTitleDownload),
        };
        let choose_str = i18n.msg(WorkbenchKey::TransferChooseFiles);
        let cancel_str = i18n.msg(WorkbenchKey::TransferCancel);
        let labels = TransferModalA11yLabels {
            title: &title_str,
            choose_files_label: &choose_str,
            cancel_label: &cancel_str,
        };
        let already_open = self.sessions.active_transfer.is_some();
        self.sessions.active_transfer = Some(ui);
        if already_open {
            a11y::update_transfer_modal_entries(&mut self.overlays.a11y, &labels, show_choose);
        } else {
            a11y::push_transfer_modal_scope(&mut self.overlays.a11y, &labels, show_choose);
        }
        let now = cx.background_executor().now();
        self.overlays
            .transfer_modal_motion
            .sync_overlay_policy(&self.chrome.motion);
        self.overlays.transfer_modal_motion.set_open_at(true, now);
        self.sync_pane_scroll_suppression(cx);
        cx.notify();
    }

    fn sync_transfer_modal_a11y_entries(&mut self) {
        let Some((show_choose, direction)) = self
            .sessions
            .active_transfer
            .as_ref()
            .map(|active| (active.awaiting_upload_selection(), active.direction))
        else {
            return;
        };
        let i18n = self.i18n_snapshot();
        let title_str = match direction {
            TransferDirection::Upload => i18n.msg(WorkbenchKey::TransferTitleUpload),
            TransferDirection::Download => i18n.msg(WorkbenchKey::TransferTitleDownload),
        };
        let choose_str = i18n.msg(WorkbenchKey::TransferChooseFiles);
        let cancel_str = i18n.msg(WorkbenchKey::TransferCancel);
        let labels = TransferModalA11yLabels {
            title: &title_str,
            choose_files_label: &choose_str,
            cancel_label: &cancel_str,
        };
        a11y::update_transfer_modal_entries(&mut self.overlays.a11y, &labels, show_choose);
    }

    fn dismiss_transfer_modal(&mut self, cx: &mut Context<Self>) {
        if self.sessions.active_transfer.take().is_some() {
            a11y::pop_modal_scope_with_nodes(
                &mut self.overlays.a11y,
                FOCUS_SCOPE_TRANSFER_MODAL,
                A11Y_NODE_TRANSFER_DIALOG,
            );
            let now = cx.background_executor().now();
            self.overlays.transfer_modal_motion.set_open_at(false, now);
            self.sync_pane_scroll_suppression(cx);
            cx.notify();
        }
    }

    fn finish_transfer_modal(
        &mut self,
        session_id: SessionId,
        comp: &TransferCompletion,
        cx: &mut Context<Self>,
    ) {
        if self
            .sessions
            .active_transfer
            .as_ref()
            .is_some_and(|a| a.session_id == session_id && a.transfer_id == comp.transfer_id)
        {
            self.dismiss_transfer_modal(cx);
        }

        let i18n = self.i18n_snapshot();
        let proto = comp.protocol.badge_label();
        let notice = match &comp.outcome {
            TransferOutcome::Completed { files, bytes, .. } => {
                let size_str = format_bytes(*bytes);
                let msg = i18n.fmt(WorkbenchKey::transfer_toast_completed(
                    proto,
                    *files,
                    size_str.as_str(),
                ));
                SessionNotice::success(msg, 4_000)
            }
            TransferOutcome::Cancelled => {
                let msg = i18n.fmt(WorkbenchKey::transfer_toast_cancelled(proto));
                SessionNotice::info(msg, 3_000)
            }
            TransferOutcome::Failed(err) => {
                let msg = i18n.fmt(WorkbenchKey::transfer_toast_failed(proto, err.as_str()));
                SessionNotice {
                    level: NoticeLevel::Error,
                    message: msg,
                    transient_ms: 6_000,
                }
            }
        };
        self.show_session_notice(session_id, notice, cx);
    }

    fn open_transfer_native_picker(
        &mut self,
        session_id: SessionId,
        req: &TransferPromptRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let transfer_id = req.transfer_id;
        let i18n = self.i18n_snapshot();
        let win_handle = window.window_handle();

        match req.direction {
            TransferDirection::Upload => {
                let prompt = if req.allow_directories {
                    i18n.msg_shared(WorkbenchKey::TransferPickerUploadDirPrompt)
                } else {
                    i18n.msg_shared(WorkbenchKey::TransferPickerUploadPrompt)
                };
                let rx = cx.prompt_for_paths(PathPromptOptions {
                    files: true,
                    directories: req.allow_directories,
                    multiple: true,
                    prompt: Some(prompt),
                });
                cx.spawn(async move |this, cx| {
                    let decision = match rx.await {
                        Ok(Ok(Some(paths))) if !paths.is_empty() => {
                            TransferDecision::AcceptUpload(paths)
                        }
                        _ => TransferDecision::Cancel,
                    };
                    let _ = win_handle.update(cx, |_, window, cx| {
                        let _ = this.update(cx, |wb, cx| {
                            wb.apply_transfer_picker_decision(
                                session_id,
                                transfer_id,
                                decision,
                                cx,
                            );
                            window.activate_window();
                        });
                    });
                })
                .detach();
            }
            TransferDirection::Download => {
                let dl_dir = default_download_dir();
                if let Some(ref suggested) = req.suggested_filename {
                    // Use native OS Save dialog (`cx.prompt_for_new_path`) for `sz` downloads!
                    let rx = cx.prompt_for_new_path(&dl_dir, Some(suggested.as_str()));
                    cx.spawn(async move |this, cx| {
                        let decision = match rx.await {
                            Ok(Ok(Some(chosen_path))) => {
                                let fallback_dir = chosen_path
                                    .parent()
                                    .map_or_else(|| dl_dir.clone(), PathBuf::from);
                                TransferDecision::AcceptDownload(DownloadTarget::SingleFileOrDir {
                                    preferred_file: chosen_path,
                                    fallback_dir,
                                })
                            }
                            _ => TransferDecision::Cancel,
                        };
                        let _ = win_handle.update(cx, |_, window, cx| {
                            let _ = this.update(cx, |wb, cx| {
                                wb.apply_transfer_picker_decision(
                                    session_id,
                                    transfer_id,
                                    decision,
                                    cx,
                                );
                                window.activate_window();
                            });
                        });
                    })
                    .detach();
                } else {
                    // Multi-file / recursive directory `tsz` download -> native folder picker!
                    let prompt = i18n.msg_shared(WorkbenchKey::TransferPickerDownloadDirPrompt);
                    let rx = cx.prompt_for_paths(PathPromptOptions {
                        files: false,
                        directories: true,
                        multiple: false,
                        prompt: Some(prompt),
                    });
                    cx.spawn(async move |this, cx| {
                        let decision = match rx.await {
                            Ok(Ok(Some(paths))) => match paths.into_iter().next() {
                                Some(dir) => {
                                    TransferDecision::AcceptDownload(DownloadTarget::Directory(dir))
                                }
                                None => TransferDecision::Cancel,
                            },
                            _ => TransferDecision::Cancel,
                        };
                        let _ = win_handle.update(cx, |_, window, cx| {
                            let _ = this.update(cx, |wb, cx| {
                                wb.apply_transfer_picker_decision(
                                    session_id,
                                    transfer_id,
                                    decision,
                                    cx,
                                );
                                window.activate_window();
                            });
                        });
                    })
                    .detach();
                }
            }
        }
    }

    fn apply_transfer_picker_decision(
        &mut self,
        session_id: SessionId,
        transfer_id: u64,
        decision: TransferDecision,
        cx: &mut Context<Self>,
    ) {
        let Some(active) = self.sessions.active_transfer.as_mut() else {
            return;
        };
        if active.session_id != session_id || active.transfer_id != transfer_id {
            return;
        }
        // If selection already resolved (e.g. user dropped files directly onto the modal before
        // the OS picker closed), ignore stale picker results so we never disturb an accepted
        // transfer.
        if active.stage != TransferStage::AwaitingSelection {
            return;
        }

        let is_cancel = matches!(decision, TransferDecision::Cancel);
        if let Some(worker) = self.sessions.manager.get(session_id) {
            let _ = worker.respond_transfer_decision(transfer_id, decision);
        }
        if is_cancel {
            self.dismiss_transfer_modal(cx);
        } else if let Some(active) = self.sessions.active_transfer.as_mut() {
            active.stage = TransferStage::Negotiating;
            self.sync_transfer_modal_a11y_entries();
            cx.notify();
        }
    }

    pub(crate) fn handle_transfer_modal_action(
        &mut self,
        action: TransferModalAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(active) = self.sessions.active_transfer.clone() else {
            return;
        };
        match action {
            TransferModalAction::ChooseFiles => {
                if active.awaiting_upload_selection() {
                    let req = TransferPromptRequest {
                        transfer_id: active.transfer_id,
                        protocol: active.protocol,
                        direction: active.direction,
                        allow_directories: active.allow_directories,
                        suggested_filename: None,
                        file_size: active.total_bytes,
                    };
                    self.open_transfer_native_picker(active.session_id, &req, window, cx);
                }
            }
            TransferModalAction::DropFiles(paths) => {
                if active.awaiting_upload_selection() && !paths.is_empty() {
                    self.apply_transfer_picker_decision(
                        active.session_id,
                        active.transfer_id,
                        TransferDecision::AcceptUpload(paths),
                        cx,
                    );
                }
            }
            TransferModalAction::Cancel => {
                if let Some(worker) = self.sessions.manager.get(active.session_id) {
                    let _ = worker.cancel_active_transfer();
                }
                self.dismiss_transfer_modal(cx);
            }
        }
    }

    /// Cancels any active transfer owned by `session_id` (called when closing a pane/session).
    pub(super) fn cancel_session_transfer_if_active(
        &mut self,
        session_id: SessionId,
        cx: &mut Context<Self>,
    ) {
        self.sessions.pending_drop_upload.remove(&session_id);
        if let Some(worker) = self.sessions.manager.get(session_id) {
            let _ = worker.cancel_active_transfer();
        }
        if self
            .sessions
            .active_transfer
            .as_ref()
            .is_some_and(|a| a.session_id == session_id)
        {
            self.dismiss_transfer_modal(cx);
        }
    }

    /// Routes dropped OS files into an active or ready `trzsz`/`zmodem` upload session.
    ///
    /// Returns `true` when the drop was consumed for in-band terminal transfer (so callers do
    /// not forward duplicate drops to SFTP/SCP).
    pub(super) fn try_handle_transfer_file_drop(
        &mut self,
        session_id: SessionId,
        paths: &[PathBuf],
        cx: &mut Context<Self>,
    ) -> bool {
        if paths.is_empty() {
            return false;
        }

        // 1. Active transfer awaiting upload selection on this session -> accept immediately!
        if let Some(active) = self.sessions.active_transfer.as_ref()
            && active.session_id == session_id
            && active.awaiting_upload_selection()
        {
            let transfer_id = active.transfer_id;
            self.apply_transfer_picker_decision(
                session_id,
                transfer_id,
                TransferDecision::AcceptUpload(paths.to_vec()),
                cx,
            );
            return true;
        }

        // 2. Session is actively executing `trz` / `rz` -> pre-stage paths so the incoming
        //    magic header starts uploading immediately without opening an OS file dialog!
        let running_trz_or_rz = self
            .state
            .sessions
            .get(&session_id)
            .and_then(|m| m.running_command.as_deref())
            .is_some_and(command_is_trz_or_rz);
        if running_trz_or_rz {
            self.sessions
                .pending_drop_upload
                .insert(session_id, (paths.to_vec(), Instant::now()));
            return true;
        }

        // 3. Remote idle shell session where `pawsh.scp` is inactive/disabled (including
        //    `--no-default-features`): probe `is_dir()` off the UI thread and initiate `trz` /
        //    `trz -d` upload only when no foreground command or alt-screen TUI is active!
        let session_meta = self.state.sessions.get(&session_id);
        let is_remote =
            session_meta.is_some_and(|m| !m.target.is_local() && m.target.transport_id != "serial");
        let running_command = session_meta.and_then(|m| m.running_command.as_deref());
        let scp_active = self
            .services
            .plugin_host
            .is_active(&PluginId::new("pawsh.scp"));
        if let Some(worker) = self.sessions.manager.get(session_id) {
            let in_alt_screen = worker
                .latest_snapshot()
                .mode
                .contains(TerminalModeFlags::ALT_SCREEN);
            if can_auto_launch_trz_on_drop(is_remote, scp_active, running_command, in_alt_screen) {
                let drop_paths = paths.to_vec();
                self.sessions
                    .pending_drop_upload
                    .insert(session_id, (drop_paths.clone(), Instant::now()));
                let bg = cx
                    .background_executor()
                    .spawn(async move { drop_paths.iter().any(|p| p.is_dir()) });
                cx.spawn(async move |this, cx| {
                    let has_dir = bg.await;
                    let _ = this.update(cx, |wb, _| {
                        // Re-verify session is still alive, idle, and not in alt-screen before
                        // injecting `trz` into the PTY/SSH stream.
                        let still_idle = wb
                            .state
                            .sessions
                            .get(&session_id)
                            .is_some_and(|m| m.running_command.is_none());
                        let Some(worker) = wb.sessions.manager.get(session_id) else {
                            wb.sessions.pending_drop_upload.remove(&session_id);
                            return;
                        };
                        let still_normal_screen = !worker
                            .latest_snapshot()
                            .mode
                            .contains(TerminalModeFlags::ALT_SCREEN);
                        if still_idle && still_normal_screen && !worker.is_transfer_active() {
                            let cmd = if has_dir {
                                b"trz -d\r".to_vec()
                            } else {
                                b"trz\r".to_vec()
                            };
                            worker.write_bytes(cmd);
                        } else {
                            wb.sessions.pending_drop_upload.remove(&session_id);
                        }
                    });
                })
                .detach();
                return true;
            }
        }

        false
    }
}

/// Returns `true` when it is safe to auto-inject `trz` on a dropped file into a remote shell
/// session (remote non-serial session, `pawsh.scp` inactive, idle prompt with no running
/// foreground command, and NOT inside an alternate-screen TUI such as `vim`, `less`, or `htop`).
#[must_use]
pub fn can_auto_launch_trz_on_drop(
    is_remote_non_serial: bool,
    scp_active: bool,
    running_command: Option<&str>,
    in_alt_screen: bool,
) -> bool {
    is_remote_non_serial && !scp_active && running_command.is_none() && !in_alt_screen
}

/// Returns `true` when `cmd` invokes `trz` or `rz` (with optional flags/sudo prefix).
#[must_use]
pub fn command_is_trz_or_rz(cmd: &str) -> bool {
    let trimmed = cmd.trim();
    if trimmed.is_empty() {
        return false;
    }
    let first = trimmed.split_whitespace().next().unwrap_or("");
    let bin = first.rsplit(['/', '\\']).next().unwrap_or(first);
    matches!(bin, "trz" | "rz" | "lrz" | "trz.exe")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_is_trz_or_rz_recognizes_upload_commands_only() {
        assert!(command_is_trz_or_rz("trz"));
        assert!(command_is_trz_or_rz("trz -d -y"));
        assert!(command_is_trz_or_rz("/usr/local/bin/rz -be"));
        assert!(command_is_trz_or_rz("lrz"));
        assert!(!command_is_trz_or_rz("tsz foo.txt"));
        assert!(!command_is_trz_or_rz("ls -la"));
        assert!(!command_is_trz_or_rz(""));
    }

    #[test]
    fn can_auto_launch_trz_on_drop_blocks_interactive_apps_and_alt_screen() {
        // Idle remote shell with SCP disabled -> allowed.
        assert!(can_auto_launch_trz_on_drop(true, false, None, false));
        // Running foreground command (e.g. python REPL, less, vim) -> blocked!
        assert!(!can_auto_launch_trz_on_drop(
            true,
            false,
            Some("python3"),
            false
        ));
        assert!(!can_auto_launch_trz_on_drop(true, false, Some("vim"), true));
        // Alternate-screen TUI active even without OSC 133 running_command -> blocked!
        assert!(!can_auto_launch_trz_on_drop(true, false, None, true));
        // SCP active or local/serial session -> blocked!
        assert!(!can_auto_launch_trz_on_drop(true, true, None, false));
        assert!(!can_auto_launch_trz_on_drop(false, false, None, false));
    }

    #[test]
    fn active_transfer_ui_tracks_progress_and_selection_state() {
        let sid = SessionId::new();
        let req = TransferPromptRequest {
            transfer_id: 42,
            protocol: TransferProtocol::Trzsz,
            direction: TransferDirection::Upload,
            allow_directories: true,
            suggested_filename: None,
            file_size: None,
        };
        let mut ui = ActiveTerminalTransferUi::from_prompt(sid, &req);
        assert!(ui.awaiting_upload_selection());
        assert_eq!(ui.progress_fraction(), 0.0);

        ui.apply_progress(&TransferProgress {
            transfer_id: 42,
            protocol: TransferProtocol::Trzsz,
            direction: TransferDirection::Upload,
            stage: TransferStage::Transferring,
            file_name: "archive.tar.gz".to_string(),
            file_index: 1,
            total_files: 3,
            bytes_transferred: 512,
            total_bytes: Some(1024),
            speed_bytes_per_sec: 4096,
            eta_ms: Some(125),
            resumed_from_bytes: 0,
            error: None,
        });
        assert!(!ui.awaiting_upload_selection());
        assert!((ui.progress_fraction() - 0.5).abs() < 1e-6);
    }
}
