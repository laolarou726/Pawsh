//! Bilingual GPUI 0.3 Snapshot Revision History & Safe Rollback Viewer (`OVERLAY_REVISION_HISTORY`).
//!
//! Displays bounded encrypted snapshot revisions (newest-first) with timestamp, device/author
//! label, scope summary, SHA-256 content hash, read-only decrypted inspection preview, manual
//! checkpoint creation, and one-click safe rollback (automatically creating a Pre-Rollback Backup
//! snapshot first!).

use crate::PLUGIN_ID;
use crate::history::{RevisionHistoryStore, RevisionSnapshotEntry, SnapshotReason};
use crate::state::{CloudSyncMessage, SnapshotInspectionView};
use gpui::{AnyElement, FontWeight, IntoElement, ParentElement, Styled, div, px};
use pawsh_plugin_api::HostAction;
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, Card, ControlSize, EmptyState, Modal, Tone,
};
use pawsh_ui::{HostActionSink, IconName, MotionPolicy, ResolvedTheme, WorkspaceRenderView};
use std::rc::Rc;

fn dispatch(
    sink: &HostActionSink,
    msg: CloudSyncMessage,
) -> impl Fn(&mut gpui::Window, &mut gpui::App) + 'static {
    let sink = Rc::clone(sink);
    move |window, cx| {
        sink(
            HostAction::plugin_message(PLUGIN_ID, msg.clone()),
            window,
            cx,
        );
    }
}

/// Snapshot view-model passed to [`render_revision_history_modal`].
pub struct RevisionHistoryRenderSnapshot {
    pub vault_label: String,
    pub store: RevisionHistoryStore,
    pub unlocked: bool,
    pub busy: bool,
    pub inspected: Option<SnapshotInspectionView>,
    pub pending_rollback_id: Option<String>,
}

/// Renders the floating Z5 Snapshot Revision History & Safe Rollback Viewer modal.
pub fn render_revision_history_modal(
    snap: &RevisionHistoryRenderSnapshot,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let comp = &theme.components;
    let motion = view.effective_motion();

    let subtitle = view.t_args(
        "cloud_sync.history.modal.subtitle",
        &[
            ("vault", snap.vault_label.as_str()),
            ("count", &snap.store.entries.len().to_string()),
        ],
    );

    let mut body = div().flex().flex_col().gap(px(10.0));

    // Top action bar: Create Manual Checkpoint
    body = body.child(
        div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(theme.text_muted)
                    .child(view.t_args(
                        "cloud_sync.history.summary",
                        &[
                            ("count", &snap.store.entries.len().to_string()),
                            ("max", &snap.store.max_entries.to_string()),
                        ],
                    )),
            )
            .child(
                Button::new(
                    "history-create-checkpoint",
                    view.t("cloud_sync.action.create_checkpoint").into_owned(),
                    comp,
                )
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Xs)
                .icon(IconName::Plus)
                .disabled(snap.busy || !snap.unlocked)
                .motion(motion)
                .on_click(dispatch(sink, CloudSyncMessage::CreateManualSnapshot)),
            ),
    );

    // Optional rollback confirmation banner
    if let Some(ref target_id) = snap.pending_rollback_id
        && let Some(entry) = snap
            .store
            .entries
            .iter()
            .find(|e| &e.snapshot_id == target_id)
    {
        let warn_msg = view.t_args(
            "cloud_sync.history.rollback_warning",
            &[
                ("rev", &entry.revision.to_string()),
                ("time", entry.timestamp.as_str()),
            ],
        );
        body = body.child(
            Card::new(comp)
                .tone(Tone::Warning)
                .padding(10.0)
                .gap(8.0)
                .child(
                    Banner::new("history-rollback-warn", warn_msg, comp)
                        .tone(Tone::Warning)
                        .motion(motion),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(px(6.0))
                        .child(
                            Button::new(
                                "history-rollback-cancel",
                                view.t("cloud_sync.action.cancel").into_owned(),
                                comp,
                            )
                            .variant(ButtonVariant::Ghost)
                            .size(ControlSize::Xs)
                            .motion(motion)
                            .on_click(dispatch(sink, CloudSyncMessage::CancelRollbackRequest)),
                        )
                        .child(
                            Button::new(
                                "history-rollback-confirm",
                                view.t("cloud_sync.history.confirm_rollback").into_owned(),
                                comp,
                            )
                            .variant(ButtonVariant::Primary)
                            .size(ControlSize::Xs)
                            .icon(IconName::RotateCcw)
                            .disabled(snap.busy || !snap.unlocked)
                            .motion(motion)
                            .on_click(dispatch(
                                sink,
                                CloudSyncMessage::ConfirmRollback(target_id.clone()),
                            )),
                        ),
                ),
        );
    }

    // Optional inspected snapshot preview card
    if let Some(ref info) = snap.inspected {
        body = body.child(render_inspected_preview(info, view, theme));
    }

    // Revision entries list
    if snap.store.entries.is_empty() {
        body = body.child(
            EmptyState::new(view.t("cloud_sync.history.empty").into_owned(), comp)
                .icon(IconName::RotateCcw),
        );
    } else {
        let mut list = div().flex().flex_col().gap(px(8.0));
        for (idx, entry) in snap.store.entries.iter().enumerate() {
            list = list.child(render_history_row(
                idx,
                entry,
                snap.unlocked,
                snap.busy,
                view,
                theme,
                motion,
                sink,
            ));
        }
        body = body.child(list);
    }

    let footer = Button::new(
        "history-modal-close",
        view.t("cloud_sync.action.close").into_owned(),
        comp,
    )
    .variant(ButtonVariant::Secondary)
    .size(ControlSize::Sm)
    .motion(motion)
    .on_click(dispatch(sink, CloudSyncMessage::CloseRevisionHistory));

    let vw = f32::from(view.viewport_size.width);
    let vh = f32::from(view.viewport_size.height);
    let modal_w = if vw > 1.0 {
        (vw - 40.0).clamp(320.0, 740.0)
    } else {
        740.0
    };
    let modal_max_h = if vh > 1.0 {
        (vh - 48.0).clamp(280.0, 600.0)
    } else {
        600.0
    };

    Modal::new("cloud-sync-history-modal", comp)
        .width(modal_w)
        .max_height(modal_max_h)
        .scrollable(true)
        .title(view.t("cloud_sync.history.modal.title").into_owned())
        .subtitle(subtitle)
        .icon(IconName::RotateCcw)
        .close_icon(IconName::Close)
        .motion(motion)
        .on_dismiss(dispatch(sink, CloudSyncMessage::CloseRevisionHistory))
        .child(body)
        .footer(footer)
        .into_any_element()
}

fn render_inspected_preview(
    info: &SnapshotInspectionView,
    view: &WorkspaceRenderView<'_>,
    theme: &ResolvedTheme,
) -> AnyElement {
    let comp = &theme.components;
    let counts = view.t_args(
        "cloud_sync.history.item_counts",
        &[
            ("sections", &info.item_summary.settings_sections.to_string()),
            ("hosts", &info.item_summary.ssh_hosts.to_string()),
            ("tunnels", &info.item_summary.ssh_tunnels.to_string()),
            ("creds", &info.item_summary.credentials.to_string()),
            ("keys", &info.item_summary.ssh_keys.to_string()),
            ("scopes", &info.item_summary.contributor_scopes.to_string()),
        ],
    );
    let mut card = Card::new(comp)
        .tone(Tone::Accent)
        .padding(10.0)
        .gap(6.0)
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(12.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text)
                        .child(format!(
                            "{} · rev #{}",
                            view.t("cloud_sync.history.inspected_title"),
                            info.revision
                        )),
                )
                .child(
                    div()
                        .text_size(px(10.5))
                        .text_color(theme.text_muted)
                        .child(info.timestamp.clone()),
                ),
        )
        .child(
            div()
                .text_size(px(11.0))
                .text_color(theme.text_muted)
                .child(counts),
        );

    if !info.ssh_host_labels.is_empty() {
        card = card.child(
            div()
                .text_size(px(11.0))
                .text_color(theme.text)
                .child(format!("SSH: {}", info.ssh_host_labels.join(", "))),
        );
    }
    if !info.credential_labels.is_empty() {
        card = card.child(
            div()
                .text_size(px(11.0))
                .text_color(theme.text)
                .child(format!(
                    "Vault Credentials (encrypted): {}",
                    info.credential_labels.join(", ")
                )),
        );
    }
    if !info.contributor_scopes.is_empty() {
        card = card.child(
            div()
                .text_size(px(11.0))
                .text_color(theme.text)
                .child(format!("Scopes: {}", info.contributor_scopes.join(", "))),
        );
    }

    card.into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_history_row(
    idx: usize,
    entry: &RevisionSnapshotEntry,
    unlocked: bool,
    busy: bool,
    view: &WorkspaceRenderView<'_>,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let comp = &theme.components;
    let reason_tone = match entry.reason {
        SnapshotReason::PreRollbackBackup => Tone::Warning,
        SnapshotReason::PostPush | SnapshotReason::PostPull => Tone::Success,
        SnapshotReason::ManualCheckpoint => Tone::Accent,
        _ => Tone::Neutral,
    };
    let short_hash = &entry.content_hash[..entry.content_hash.len().min(12)];
    let hash_line = view.t_args("cloud_sync.history.hash_label", &[("hash", short_hash)]);
    let counts = view.t_args(
        "cloud_sync.history.item_counts",
        &[
            (
                "sections",
                &entry.item_summary.settings_sections.to_string(),
            ),
            ("hosts", &entry.item_summary.ssh_hosts.to_string()),
            ("tunnels", &entry.item_summary.ssh_tunnels.to_string()),
            ("creds", &entry.item_summary.credentials.to_string()),
            ("keys", &entry.item_summary.ssh_keys.to_string()),
            ("scopes", &entry.item_summary.contributor_scopes.to_string()),
        ],
    );

    let mut scope_pills = div().flex().items_center().flex_wrap().gap(px(4.0));
    for sc in &entry.scopes {
        scope_pills = scope_pills.child(Badge::new(sc.clone(), comp).tone(Tone::Neutral));
    }

    Card::new(comp)
        .padding(10.0)
        .gap(6.0)
        .child(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(160.0))
                        .flex()
                        .items_center()
                        .flex_wrap()
                        .gap(px(6.0))
                        .child(
                            div()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.text)
                                .child(format!("rev #{}", entry.revision)),
                        )
                        .child(
                            Badge::new(view.t(entry.reason.i18n_key()).into_owned(), comp)
                                .tone(reason_tone),
                        )
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(theme.text_muted)
                                .child(format!("{} · {}", entry.author_label, entry.timestamp)),
                        ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            Button::new(
                                ("history-inspect", idx),
                                view.t("cloud_sync.history.inspect").into_owned(),
                                comp,
                            )
                            .variant(ButtonVariant::Ghost)
                            .size(ControlSize::Xs)
                            .icon(IconName::Eye)
                            .disabled(busy || !unlocked)
                            .motion(motion)
                            .on_click(dispatch(
                                sink,
                                CloudSyncMessage::InspectSnapshot(entry.snapshot_id.clone()),
                            )),
                        )
                        .child(
                            Button::new(
                                ("history-rollback", idx),
                                view.t("cloud_sync.history.rollback").into_owned(),
                                comp,
                            )
                            .variant(ButtonVariant::Secondary)
                            .size(ControlSize::Xs)
                            .icon(IconName::RotateCcw)
                            .disabled(busy || !unlocked)
                            .motion(motion)
                            .on_click(dispatch(
                                sink,
                                CloudSyncMessage::RequestRollback(entry.snapshot_id.clone()),
                            )),
                        ),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .flex_wrap()
                .gap(px(6.0))
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(theme.text_muted)
                        .child(counts),
                )
                .child(
                    div()
                        .text_size(px(10.5))
                        .text_color(theme.text_muted)
                        .child(hash_line),
                ),
        )
        .child(scope_pills)
        .into_any_element()
}
