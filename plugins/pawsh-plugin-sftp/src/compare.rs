//! Folder Compare & 1-Way / 2-Way Sync state machine, async runner, and mandatory Dry-Run
//! Preview modal for `pawsh.sftp`.

use crate::ACTIONS;
use crate::i18n::SftpKey;
use crate::icons::icon_for_path;
use crate::state::{
    SftpInstanceKey, SftpInstanceSnapshot, SftpSessionPane, SftpSharedState, SftpUiMsg,
};
use crate::transfer_ops::format_sftp_error;
use gpui_kit::{
    AnyElement, IntoElement, ListSizingBehavior, ParentElement, SharedString, Styled, div, px,
};
use pawsh_core::{CoreKey, I18nSnapshot, format_bytes};
use pawsh_ssh::{
    CompareEntry, CompareMethod, CompareStatus, DEFAULT_MTIME_TOLERANCE_SECS, FolderCompareOptions,
    FolderCompareReport, PlannedSyncAction, SftpDirEntry, SftpError, SftpFileKind, SftpMetadata,
    SyncDirection, TransferCancelToken, compare_folders, join_remote_path,
};
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, Checkbox, Chip, EmptyState, Modal, VirtualList,
};
use pawsh_ui::motion::MotionPolicy;
use pawsh_ui::ui_rem;
use pawsh_ui::{
    ControlSize, HostActionSink, I18nUiExt, IconName, ResolvedTheme, Tone, WorkspaceRenderView,
    render_icon,
};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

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
        "monospace"
    }
}

/// Interactive state for the Folder Compare & Sync Dry-Run Preview modal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderCompareModalState {
    pub local_root: PathBuf,
    pub remote_root: String,
    pub direction: SyncDirection,
    pub use_hash: bool,
    pub mtime_tolerance_secs: u64,
    pub include_hidden: bool,
    pub scanning: bool,
    pub executing: bool,
    pub report: Option<FolderCompareReport>,
    pub error: Option<String>,
}

impl FolderCompareModalState {
    pub fn new(local_root: PathBuf, remote_root: String, include_hidden: bool) -> Self {
        Self {
            local_root,
            remote_root,
            direction: SyncDirection::TwoWay,
            use_hash: false,
            mtime_tolerance_secs: DEFAULT_MTIME_TOLERANCE_SECS,
            include_hidden,
            scanning: false,
            executing: false,
            report: None,
            error: None,
        }
    }

    pub fn build_options(&self) -> FolderCompareOptions {
        let mut opts = FolderCompareOptions::new(self.local_root.clone(), self.remote_root.clone());
        opts.direction = self.direction;
        opts.method = if self.use_hash {
            CompareMethod::Sha256Hash {
                mtime_tolerance_secs: self.mtime_tolerance_secs,
            }
        } else {
            CompareMethod::SizeAndMtime {
                mtime_tolerance_secs: self.mtime_tolerance_secs,
            }
        };
        opts.include_hidden = self.include_hidden;
        opts
    }

    pub fn can_execute(&self) -> bool {
        !self.scanning
            && !self.executing
            && self
                .report
                .as_ref()
                .is_some_and(|r| r.selected_executable_count() > 0)
    }
}

fn dispatch(
    sink: &HostActionSink,
    msg: SftpUiMsg,
) -> impl Fn(&mut gpui_kit::Window, &mut gpui_kit::App) + 'static {
    let sink = Rc::clone(sink);
    move |window, cx| {
        sink(ACTIONS.message(msg.clone()), window, cx);
    }
}

/// Starts or restarts an asynchronous recursive folder comparison for `key`.
pub(crate) fn spawn_folder_compare(shared: &Arc<SftpSharedState>, key: SftpInstanceKey) {
    let Some((client, opts, cancel)) = shared.prepare_compare_scan(key) else {
        return;
    };
    let shared = Arc::clone(shared);
    shared.tokio_handle().spawn(async move {
        let res = compare_folders(&client, &opts, &cancel).await;
        shared.finish_compare_scan(key, res);
    });
}

/// Executes all checked Upload/Download entries from the dry-run preview plan via the bounded
/// parallel transfer scheduler.
pub(crate) fn spawn_execute_compare_sync(shared: &Arc<SftpSharedState>, key: SftpInstanceKey) {
    let Some((client, report)) = shared.take_compare_plan_for_execution(key) else {
        return;
    };

    let mut remote_dirs_to_create: Vec<String> = Vec::new();
    let mut local_dirs_to_create: Vec<PathBuf> = Vec::new();
    let mut selected_dir_ops = 0usize;
    let mut upload_jobs: Vec<(PathBuf, String, u64)> = Vec::new();
    let mut download_jobs: Vec<(SftpDirEntry, PathBuf)> = Vec::new();

    for entry in &report.entries {
        if !entry.selected || !entry.planned_action.is_executable() {
            continue;
        }
        let local_path = join_local_rel(&report.local_root, &entry.relative_path);
        let remote_path = join_remote_path(&report.remote_root, &entry.relative_path);

        if entry.is_dir {
            match entry.planned_action {
                PlannedSyncAction::Upload => {
                    remote_dirs_to_create.push(remote_path);
                    selected_dir_ops += 1;
                }
                PlannedSyncAction::Download => {
                    local_dirs_to_create.push(local_path);
                    selected_dir_ops += 1;
                }
                PlannedSyncAction::Skip | PlannedSyncAction::Conflict => {}
            }
            continue;
        }

        match entry.planned_action {
            PlannedSyncAction::Upload => {
                if let Some(parent_rel) = entry.relative_path.rsplit_once('/').map(|(p, _)| p)
                    && !parent_rel.is_empty()
                {
                    remote_dirs_to_create.push(join_remote_path(&report.remote_root, parent_rel));
                }
                upload_jobs.push((local_path, remote_path, entry.local_size.unwrap_or(0)));
            }
            PlannedSyncAction::Download => {
                let name = entry
                    .relative_path
                    .rsplit('/')
                    .next()
                    .unwrap_or(&entry.relative_path)
                    .to_string();
                let target_dir = local_path
                    .parent()
                    .map_or_else(|| report.local_root.clone(), Path::to_path_buf);
                let dir_entry = SftpDirEntry {
                    name,
                    path: remote_path,
                    longname: String::new(),
                    metadata: SftpMetadata {
                        kind: SftpFileKind::File,
                        size: entry.remote_size.unwrap_or(0),
                        permissions: 0o644,
                        uid: None,
                        gid: None,
                        mtime: entry.remote_mtime,
                        atime: None,
                    },
                };
                download_jobs.push((dir_entry, target_dir));
            }
            PlannedSyncAction::Skip | PlannedSyncAction::Conflict => {}
        }
    }

    let total_jobs = upload_jobs.len() + download_jobs.len();
    if total_jobs == 0 && remote_dirs_to_create.is_empty() && local_dirs_to_create.is_empty() {
        shared.finish_compare_execution(key, Ok(0));
        return;
    }

    let shared_clone = Arc::clone(shared);
    shared.tokio_handle().spawn(async move {
        // Ensure nested remote parent directories exist before parallel file uploads start.
        remote_dirs_to_create.sort();
        remote_dirs_to_create.dedup();
        for rdir in &remote_dirs_to_create {
            if let Err(err) = ensure_remote_dir_parents(&client, &report.remote_root, rdir).await {
                shared_clone.finish_compare_execution(key, Err(format_sftp_error(&err)));
                return;
            }
        }

        // Create any planned (including empty) local directories for Download sync.
        local_dirs_to_create.sort();
        local_dirs_to_create.dedup();
        for ldir in &local_dirs_to_create {
            if let Err(err) = tokio::fs::create_dir_all(ldir).await {
                shared_clone.finish_compare_execution(key, Err(err.to_string()));
                return;
            }
        }

        let had_upload_jobs = !upload_jobs.is_empty();
        let had_download_jobs = !download_jobs.is_empty();
        for (local_path, remote_path, size) in upload_jobs {
            shared_clone.spawn_upload_to_remote_path(key, local_path, remote_path, false, size);
        }
        for (entry, target_dir) in download_jobs {
            shared_clone.spawn_download_to_dir(key, entry, target_dir);
        }

        if !remote_dirs_to_create.is_empty() && !had_upload_jobs {
            shared_clone.spawn_refresh_remote(key);
        }
        if !local_dirs_to_create.is_empty() && !had_download_jobs {
            shared_clone.spawn_refresh_local(key);
        }

        let reported_count = if total_jobs > 0 {
            total_jobs
        } else {
            selected_dir_ops
        };
        shared_clone.finish_compare_execution(key, Ok(reported_count));
    });
}

async fn ensure_remote_dir_parents(
    client: &pawsh_ssh::SftpClient,
    remote_root: &str,
    target_dir: &str,
) -> Result<(), SftpError> {
    let rel = target_dir
        .strip_prefix(remote_root)
        .unwrap_or(target_dir)
        .trim_start_matches('/');
    let mut current = remote_root.to_string();
    for seg in rel.split('/') {
        if seg.is_empty() {
            continue;
        }
        current = join_remote_path(&current, seg);
        if let Err(err) = client.mkdir(&current, Some(0o755)).await {
            if err.is_timeout() || matches!(err, SftpError::Closed | SftpError::Cancelled) {
                return Err(err);
            }
            if !client.stat(&current).await.is_ok_and(|m| m.is_dir()) {
                return Err(err);
            }
        }
    }
    Ok(())
}

fn join_local_rel(root: &Path, rel: &str) -> PathBuf {
    let mut out = root.to_path_buf();
    for seg in rel.split('/') {
        if !seg.is_empty() {
            out.push(seg);
        }
    }
    out
}

/// Renders the mandatory Dry-Run Preview modal for Folder Compare & 1-Way / 2-Way Sync.
pub fn render_compare_modal(
    snap: &SftpInstanceSnapshot,
    state: &FolderCompareModalState,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();
    let key = snap.key;
    let slug = key.id_slug();

    let subtitle = format!("{}  ↔  {}", state.local_root.display(), state.remote_root);

    let dir_bar = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(ui_rem(6.0))
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(ui_rem(5.0))
                .child(
                    Chip::new(
                        format!("sftp-{slug}-cmp-dir-up"),
                        view.msg(SftpKey::CompareDirUpload),
                        ct,
                    )
                    .size(ControlSize::Xs)
                    .icon(IconName::Upload)
                    .active(state.direction == SyncDirection::UploadLocalToRemote)
                    .disabled(state.executing)
                    .motion(motion)
                    .on_click(dispatch(
                        sink,
                        SftpUiMsg::SetCompareDirection {
                            key,
                            direction: SyncDirection::UploadLocalToRemote,
                        },
                    )),
                )
                .child(
                    Chip::new(
                        format!("sftp-{slug}-cmp-dir-down"),
                        view.msg(SftpKey::CompareDirDownload),
                        ct,
                    )
                    .size(ControlSize::Xs)
                    .icon(IconName::Download)
                    .active(state.direction == SyncDirection::DownloadRemoteToLocal)
                    .disabled(state.executing)
                    .motion(motion)
                    .on_click(dispatch(
                        sink,
                        SftpUiMsg::SetCompareDirection {
                            key,
                            direction: SyncDirection::DownloadRemoteToLocal,
                        },
                    )),
                )
                .child(
                    Chip::new(
                        format!("sftp-{slug}-cmp-dir-two"),
                        view.msg(SftpKey::CompareDirTwoWay),
                        ct,
                    )
                    .size(ControlSize::Xs)
                    .icon(IconName::ArrowLeftRight)
                    .active(state.direction == SyncDirection::TwoWay)
                    .disabled(state.executing)
                    .motion(motion)
                    .on_click(dispatch(
                        sink,
                        SftpUiMsg::SetCompareDirection {
                            key,
                            direction: SyncDirection::TwoWay,
                        },
                    )),
                ),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(ui_rem(5.0))
                .child(
                    Chip::new(
                        format!("sftp-{slug}-cmp-hash"),
                        view.msg(if state.use_hash {
                            SftpKey::CompareMethodHash
                        } else {
                            SftpKey::CompareMethodSizeMtime
                        }),
                        ct,
                    )
                    .size(ControlSize::Xs)
                    .icon(IconName::Fingerprint)
                    .active(state.use_hash)
                    .disabled(state.scanning || state.executing)
                    .motion(motion)
                    .on_click(dispatch(sink, SftpUiMsg::ToggleCompareHash(key))),
                )
                .child(
                    Chip::new(
                        format!("sftp-{slug}-cmp-hidden"),
                        view.msg(SftpKey::RsearchHidden),
                        ct,
                    )
                    .size(ControlSize::Xs)
                    .active(state.include_hidden)
                    .disabled(state.scanning || state.executing)
                    .motion(motion)
                    .on_click(dispatch(sink, SftpUiMsg::ToggleCompareHidden(key))),
                )
                .child(if state.scanning {
                    Button::new(
                        format!("sftp-{slug}-cmp-stop"),
                        view.msg(SftpKey::RsearchStop),
                        ct,
                    )
                    .variant(ButtonVariant::DangerOutline)
                    .size(ControlSize::Xs)
                    .motion(motion)
                    .on_click(dispatch(sink, SftpUiMsg::CancelFolderCompare(key)))
                } else {
                    Button::new(
                        format!("sftp-{slug}-cmp-rescan"),
                        view.msg(SftpKey::CompareRescan),
                        ct,
                    )
                    .variant(ButtonVariant::Secondary)
                    .size(ControlSize::Xs)
                    .icon(IconName::RefreshCw)
                    .disabled(state.executing)
                    .motion(motion)
                    .on_click(dispatch(sink, SftpUiMsg::RunFolderCompare(key)))
                }),
        );

    let mut body_col = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(8.0))
        .child(dir_bar);

    if let Some(ref err) = state.error {
        body_col = body_col.child(
            Banner::new(format!("sftp-{slug}-cmp-err"), err.clone(), ct)
                .tone(Tone::Danger)
                .icon(IconName::AlertCircle)
                .motion(motion),
        );
    }

    if state.scanning {
        body_col = body_col.child(
            EmptyState::new(view.msg(SftpKey::CompareScanning), ct)
                .icon(IconName::FolderSync)
                .motion(motion),
        );
    } else if let Some(ref report) = state.report {
        if let Some(ref note) = report.hash_fallback_note {
            body_col = body_col.child(
                Banner::new(
                    format!("sftp-{slug}-cmp-hash-note"),
                    view.fmt(SftpKey::compare_hash_fallback(note)),
                    ct,
                )
                .tone(Tone::Warning)
                .icon(IconName::Info)
                .motion(motion),
            );
        }

        let up_bytes = format_bytes(report.planned_upload_bytes());
        let dl_bytes = format_bytes(report.planned_download_bytes());
        let mut summary_badges = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(ui_rem(6.0))
            .child(
                Badge::new(
                    view.fmt(SftpKey::compare_summary_uploads(
                        report.planned_upload_count(),
                        &up_bytes,
                    )),
                    ct,
                )
                .tone(Tone::Accent)
                .size(ControlSize::Xs),
            )
            .child(
                Badge::new(
                    view.fmt(SftpKey::compare_summary_downloads(
                        report.planned_download_count(),
                        &dl_bytes,
                    )),
                    ct,
                )
                .tone(Tone::Success)
                .size(ControlSize::Xs),
            );
        if report.conflict_count() > 0 {
            summary_badges = summary_badges.child(
                Badge::new(
                    view.fmt(SftpKey::compare_summary_conflicts(report.conflict_count())),
                    ct,
                )
                .tone(Tone::Danger)
                .size(ControlSize::Xs),
            );
        }
        summary_badges = summary_badges.child(
            Badge::new(
                view.fmt(SftpKey::compare_summary_skipped(report.skip_count())),
                ct,
            )
            .tone(Tone::Neutral)
            .size(ControlSize::Xs),
        );
        if report.truncated {
            summary_badges = summary_badges.child(
                Badge::new(view.msg(SftpKey::RsearchTruncated), ct)
                    .tone(Tone::Warning)
                    .size(ControlSize::Xs),
            );
        }

        let summary_row = div()
            .w_full()
            .px(ui_rem(8.0))
            .py(ui_rem(6.0))
            .rounded(px(ct.radius_sm))
            .bg(theme.control_bg)
            .border_1()
            .border_color(theme.divider_hairline)
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(ui_rem(6.0))
            .child(summary_badges)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(ui_rem(4.0))
                    .child(
                        Button::new(
                            format!("sftp-{slug}-cmp-sel-all"),
                            view.msg(SftpKey::CompareSelectAll),
                            ct,
                        )
                        .variant(ButtonVariant::Ghost)
                        .size(ControlSize::Xs)
                        .motion(motion)
                        .on_click(dispatch(
                            sink,
                            SftpUiMsg::CompareSelectAll {
                                key,
                                selected: true,
                            },
                        )),
                    )
                    .child(
                        Button::new(
                            format!("sftp-{slug}-cmp-sel-none"),
                            view.msg(SftpKey::CompareSelectNone),
                            ct,
                        )
                        .variant(ButtonVariant::Ghost)
                        .size(ControlSize::Xs)
                        .motion(motion)
                        .on_click(dispatch(
                            sink,
                            SftpUiMsg::CompareSelectAll {
                                key,
                                selected: false,
                            },
                        )),
                    ),
            );
        body_col = body_col.child(summary_row);

        let file_rows: Rc<[CompareEntry]> = report
            .entries
            .iter()
            .filter(|e| !e.is_dir)
            .cloned()
            .collect::<Vec<_>>()
            .into();
        if file_rows.is_empty() {
            body_col = body_col.child(
                EmptyState::new(view.msg(SftpKey::CompareEmpty), ct)
                    .icon(IconName::Check)
                    .motion(motion),
            );
        } else {
            let row_count = file_rows.len();
            let slug_rc: Rc<str> = Rc::from(slug.as_str());
            let theme_arc = Arc::clone(view.theme);
            let i18n_clone = view.i18n.as_ref().clone();
            let sink_rc = Rc::clone(sink);

            let table = VirtualList::uniform_measured_item(
                SharedString::from(format!("sftp-{slug}-cmp-table")),
                row_count,
                move |idx, _, _| {
                    let Some(entry) = file_rows.get(idx) else {
                        return div().into_any_element();
                    };
                    render_compare_row(
                        key,
                        &slug_rc,
                        idx,
                        entry,
                        theme_arc.as_ref(),
                        &i18n_clone,
                        motion,
                        &sink_rc,
                    )
                },
            )
            .sizing_behavior(ListSizingBehavior::Infer)
            .motion(motion)
            .w_full()
            .max_h(ui_rem(320.0))
            .rounded(px(ct.radius_sm))
            .border_1()
            .border_color(theme.divider_hairline)
            .bg(theme.control_bg);
            body_col = body_col.child(table);
        }
    }

    let exec_count = state
        .report
        .as_ref()
        .map_or(0, FolderCompareReport::selected_executable_count);
    let exec_bytes = state
        .report
        .as_ref()
        .map_or(0, FolderCompareReport::selected_total_bytes);
    let exec_bytes_str = format_bytes(exec_bytes);
    let exec_label = if state.executing {
        view.msg(SftpKey::CompareExecuting)
    } else if exec_count > 0 {
        view.fmt(SftpKey::compare_execute_count(exec_count, &exec_bytes_str))
    } else {
        view.msg(SftpKey::CompareExecute)
    };

    let footer = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_end()
        .gap(ui_rem(8.0))
        .child(
            Button::new(
                format!("sftp-{slug}-cmp-close"),
                view.msg(CoreKey::CommonClose),
                ct,
            )
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Sm)
            .motion(motion)
            .on_click(dispatch(sink, SftpUiMsg::CloseFolderCompare(key))),
        )
        .child(
            Button::new(format!("sftp-{slug}-cmp-exec"), exec_label, ct)
                .variant(ButtonVariant::Primary)
                .size(ControlSize::Sm)
                .icon(IconName::FolderSync)
                .disabled(!state.can_execute())
                .motion(motion)
                .on_click(dispatch(sink, SftpUiMsg::ExecuteFolderCompare(key))),
        );

    Modal::new(format!("sftp-{slug}-compare-modal"), ct)
        .width(720.0)
        .max_height(660.0)
        .scrollable(true)
        .title(view.msg(SftpKey::CompareTitle))
        .subtitle(subtitle)
        .icon(IconName::FolderSync)
        .close_icon(IconName::Close)
        .motion(motion)
        .on_dismiss(dispatch(sink, SftpUiMsg::CloseFolderCompare(key)))
        .footer(footer)
        .child(body_col)
        .into_any_element()
}

#[allow(
    clippy::too_many_arguments,
    reason = "compare row renderer threads instance key, slug, index, entry, theme, i18n, motion, and sink"
)]
fn render_compare_row(
    key: SftpInstanceKey,
    slug: &str,
    idx: usize,
    entry: &CompareEntry,
    theme: &ResolvedTheme,
    i18n: &I18nSnapshot,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &theme.components;
    let rel = entry.relative_path.clone();

    let (status_key, status_tone) = match entry.status {
        CompareStatus::OnlyLocal => (SftpKey::CompareStatusOnlyLocal, Tone::Accent),
        CompareStatus::OnlyRemote => (SftpKey::CompareStatusOnlyRemote, Tone::Success),
        CompareStatus::LocalNewer => (SftpKey::CompareStatusLocalNewer, Tone::Accent),
        CompareStatus::RemoteNewer => (SftpKey::CompareStatusRemoteNewer, Tone::Success),
        CompareStatus::DifferentContent => (SftpKey::CompareStatusDifferent, Tone::Warning),
        CompareStatus::Identical => (SftpKey::CompareStatusIdentical, Tone::Neutral),
        CompareStatus::Conflict => (SftpKey::CompareStatusConflict, Tone::Danger),
    };

    let (action_key, action_tone) = match entry.planned_action {
        PlannedSyncAction::Upload => (SftpKey::CompareActionUpload, Tone::Accent),
        PlannedSyncAction::Download => (SftpKey::CompareActionDownload, Tone::Success),
        PlannedSyncAction::Skip => (SftpKey::CompareActionSkip, Tone::Neutral),
        PlannedSyncAction::Conflict => (SftpKey::CompareActionConflict, Tone::Danger),
    };

    let size_summary = format!(
        "{} / {}",
        entry
            .local_size
            .map_or_else(|| "—".to_string(), format_bytes),
        entry
            .remote_size
            .map_or_else(|| "—".to_string(), format_bytes),
    );

    let mut right = div()
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(ui_rem(5.0))
        .child(
            div()
                .font_family(platform_mono_font())
                .text_size(ui_rem(10.0))
                .text_color(theme.text_muted)
                .whitespace_nowrap()
                .child(SharedString::from(size_summary)),
        )
        .child(
            Badge::new(i18n.msg_shared(status_key), ct)
                .tone(status_tone)
                .size(ControlSize::Xs),
        );

    if entry.planned_action == PlannedSyncAction::Conflict {
        if entry.local_size.is_some() {
            right = right.child(
                Button::new(
                    format!("sftp-{slug}-cmp-res-up-{idx}"),
                    i18n.msg_shared(SftpKey::CompareActionUpload),
                    ct,
                )
                .variant(ButtonVariant::Subtle)
                .size(ControlSize::Xs)
                .motion(motion)
                .on_click(dispatch(
                    sink,
                    SftpUiMsg::ResolveCompareEntry {
                        key,
                        relative_path: rel.clone(),
                        action: PlannedSyncAction::Upload,
                    },
                )),
            );
        }
        if entry.remote_size.is_some() {
            right = right.child(
                Button::new(
                    format!("sftp-{slug}-cmp-res-dl-{idx}"),
                    i18n.msg_shared(SftpKey::CompareActionDownload),
                    ct,
                )
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Xs)
                .motion(motion)
                .on_click(dispatch(
                    sink,
                    SftpUiMsg::ResolveCompareEntry {
                        key,
                        relative_path: rel.clone(),
                        action: PlannedSyncAction::Download,
                    },
                )),
            );
        }
        right = right.child(
            Button::new(
                format!("sftp-{slug}-cmp-res-skip-{idx}"),
                i18n.msg_shared(SftpKey::CompareActionSkip),
                ct,
            )
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Xs)
            .motion(motion)
            .on_click(dispatch(
                sink,
                SftpUiMsg::ResolveCompareEntry {
                    key,
                    relative_path: rel.clone(),
                    action: PlannedSyncAction::Skip,
                },
            )),
        );
    } else {
        right = right.child(
            Badge::new(i18n.msg_shared(action_key), ct)
                .tone(action_tone)
                .size(ControlSize::Xs),
        );
    }

    let check_enabled = entry.planned_action.is_executable();
    let checkbox = Checkbox::new(
        format!("sftp-{slug}-cmp-chk-{idx}"),
        entry.selected && check_enabled,
        IconName::Check,
        ct,
    )
    .disabled(!check_enabled)
    .motion(motion)
    .on_toggle(dispatch(
        sink,
        SftpUiMsg::ToggleCompareEntry {
            key,
            relative_path: rel,
        },
    ));

    div()
        .w_full()
        .px(ui_rem(8.0))
        .py(ui_rem(5.0))
        .border_b_1()
        .border_color(theme.divider_hairline)
        .flex()
        .items_center()
        .justify_between()
        .gap(ui_rem(6.0))
        .child(
            div()
                .flex_1()
                .min_w(ui_rem(160.0))
                .flex()
                .items_center()
                .gap(ui_rem(6.0))
                .child(checkbox)
                .child(
                    render_icon(
                        icon_for_path(entry.is_dir, &entry.relative_path),
                        13.0,
                        theme.accent,
                    )
                    .flex_shrink_0(),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .font_family(platform_mono_font())
                        .text_size(ui_rem(11.0))
                        .text_color(theme.text)
                        .truncate()
                        .child(SharedString::from(entry.relative_path.clone())),
                ),
        )
        .child(right)
        .into_any_element()
}

/// Keeps `TransferCancelToken` cleanly owned per pane while scanning.
pub(crate) fn new_compare_cancel_token() -> TransferCancelToken {
    TransferCancelToken::new()
}

impl SftpSharedState {
    pub fn open_compare_instance(&self) -> Option<SftpInstanceKey> {
        self.instances
            .read()
            .iter()
            .find_map(|(&k, p)| p.snap.compare.is_some().then_some(k))
    }

    pub fn open_folder_compare(self: &Arc<Self>, key: SftpInstanceKey) {
        let blocked_by_drives = {
            let mut guard = self.instances.write();
            let cfg = self.config.read().clone();
            let pane = guard
                .entry(key)
                .or_insert_with(|| SftpSessionPane::new(key, &cfg));
            if pane.snap.local_showing_drives {
                pane.snap.status_banner = Some((
                    true,
                    pawsh_core::global_i18n()
                        .msg(SftpKey::ErrorSelectLocalFolder)
                        .into_owned(),
                ));
                true
            } else {
                pane.snap.compare = Some(FolderCompareModalState::new(
                    pane.snap.local_dir.clone(),
                    pane.snap.remote_dir.clone(),
                    pane.snap.show_hidden,
                ));
                Self::refresh_open_modal_flag(&guard, &self.has_open_modal);
                false
            }
        };
        self.bump_revision();
        if !blocked_by_drives {
            spawn_folder_compare(self, key);
        }
    }

    pub fn close_folder_compare(&self, key: SftpInstanceKey) {
        {
            let mut guard = self.instances.write();
            if let Some(pane) = guard.get_mut(&key) {
                pane.cancel_compare();
                pane.snap.compare = None;
            }
            Self::refresh_open_modal_flag(&guard, &self.has_open_modal);
        }
        self.bump_revision();
    }

    pub fn cancel_folder_compare(&self, key: SftpInstanceKey) {
        if let Some(pane) = self.instances.write().get_mut(&key) {
            pane.cancel_compare();
        }
        self.bump_revision();
    }

    pub fn mutate_compare(
        &self,
        key: SftpInstanceKey,
        f: impl FnOnce(&mut FolderCompareModalState) -> bool,
    ) -> bool {
        let changed = {
            let mut guard = self.instances.write();
            guard
                .get_mut(&key)
                .and_then(|pane| pane.snap.compare.as_mut())
                .is_some_and(f)
        };
        if changed {
            self.bump_revision();
        }
        changed
    }

    pub(crate) fn prepare_compare_scan(
        &self,
        key: SftpInstanceKey,
    ) -> Option<(
        Arc<pawsh_ssh::SftpClient>,
        FolderCompareOptions,
        TransferCancelToken,
    )> {
        let mut guard = self.instances.write();
        let pane = guard.get_mut(&key)?;
        pane.cancel_compare();
        let client = pane.client.clone()?;
        let cmp = pane.snap.compare.as_mut()?;
        let opts = cmp.build_options();
        let cancel = new_compare_cancel_token();
        pane.compare_cancel = Some(cancel.clone());
        cmp.scanning = true;
        cmp.error = None;
        drop(guard);
        self.bump_revision();
        Some((client, opts, cancel))
    }

    pub(crate) fn finish_compare_scan(
        &self,
        key: SftpInstanceKey,
        res: Result<FolderCompareReport, SftpError>,
    ) {
        {
            let mut guard = self.instances.write();
            if let Some(pane) = guard.get_mut(&key) {
                pane.compare_cancel = None;
                if let Some(ref mut cmp) = pane.snap.compare {
                    cmp.scanning = false;
                    match res {
                        Ok(report) => {
                            cmp.report = Some(report);
                            cmp.error = None;
                        }
                        Err(SftpError::Cancelled) => {}
                        Err(err) => {
                            cmp.error = Some(format_sftp_error(&err));
                        }
                    }
                }
            }
        }
        self.bump_revision();
    }

    pub(crate) fn take_compare_plan_for_execution(
        &self,
        key: SftpInstanceKey,
    ) -> Option<(Arc<pawsh_ssh::SftpClient>, FolderCompareReport)> {
        let mut guard = self.instances.write();
        let pane = guard.get_mut(&key)?;
        let client = pane.client.clone()?;
        let cmp = pane.snap.compare.as_mut()?;
        if !cmp.can_execute() {
            return None;
        }
        let report = cmp.report.clone()?;
        cmp.executing = true;
        cmp.error = None;
        drop(guard);
        self.bump_revision();
        Some((client, report))
    }

    pub(crate) fn finish_compare_execution(
        &self,
        key: SftpInstanceKey,
        res: Result<usize, String>,
    ) {
        {
            let mut guard = self.instances.write();
            if let Some(pane) = guard.get_mut(&key) {
                match res {
                    Ok(count) => {
                        pane.snap.compare = None;
                        pane.snap.status_banner = Some((
                            false,
                            pawsh_core::global_i18n().fmt(SftpKey::notice_compare_queued(count)),
                        ));
                    }
                    Err(err) => {
                        if let Some(ref mut cmp) = pane.snap.compare {
                            cmp.executing = false;
                            cmp.error = Some(err.clone());
                        }
                        pane.snap.status_banner = Some((true, err));
                    }
                }
            }
            Self::refresh_open_modal_flag(&guard, &self.has_open_modal);
        }
        self.bump_revision();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::TransferHistoryStore;
    use pawsh_core::SessionId;
    use pawsh_ssh::sftp::protocol::{
        PacketWriter, SSH_FXP_INIT, SSH_FXP_VERSION, read_packet, write_packet,
    };
    use pawsh_ssh::{SftpClient, SshSessionRegistry};
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    #[tokio::test]
    async fn compare_sync_creates_empty_downloaded_local_directories() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let base = std::env::temp_dir().join(format!(
            "pawsh-sftp-compare-empty-dir-{}-{nanos}",
            std::process::id()
        ));
        let local_root = base.join("local");
        std::fs::create_dir_all(&local_root).unwrap();

        let (client_io, mut server_io) = tokio::io::duplex(16 * 1024);
        let srv = tokio::spawn(async move {
            let init = read_packet(&mut server_io).await.unwrap();
            assert_eq!(init.packet_type, SSH_FXP_INIT);
            let mut ver = PacketWriter::new(SSH_FXP_VERSION);
            ver.write_u32(3);
            write_packet(&mut server_io, &ver.finish()).await.unwrap();
            // Keep stream open until client closes.
            while read_packet(&mut server_io).await.is_ok() {}
        });
        let client = SftpClient::from_stream(client_io).await.unwrap();

        let shared = Arc::new(SftpSharedState::with_session_registry_and_history(
            Arc::new(SshSessionRegistry::new()),
            Arc::new(TransferHistoryStore::in_memory()),
        ));
        shared.activate(None, None);
        let key = SftpInstanceKey::BoundDrawer;
        shared.set_bound_connected_with_client_for_test(
            key,
            SessionId::new(),
            "ops@sync",
            "/srv/app",
            client,
        );

        let report = FolderCompareReport {
            local_root: local_root.clone(),
            remote_root: "/srv/app".to_string(),
            direction: SyncDirection::DownloadRemoteToLocal,
            method: CompareMethod::SizeAndMtime {
                mtime_tolerance_secs: DEFAULT_MTIME_TOLERANCE_SECS,
            },
            entries: vec![CompareEntry {
                relative_path: "empty_logs/2026".to_string(),
                is_dir: true,
                status: CompareStatus::OnlyRemote,
                planned_action: PlannedSyncAction::Download,
                selected: true,
                local_size: None,
                remote_size: Some(0),
                local_mtime: None,
                remote_mtime: None,
                local_sha256: None,
                remote_sha256: None,
            }],
            truncated: false,
            hash_fallback_note: None,
        };
        assert_eq!(report.selected_executable_count(), 1);

        let mut modal =
            FolderCompareModalState::new(local_root.clone(), "/srv/app".to_string(), false);
        modal.direction = SyncDirection::DownloadRemoteToLocal;
        modal.report = Some(report);
        assert!(modal.can_execute());
        {
            let mut guard = shared.instances.write();
            guard.get_mut(&key).unwrap().snap.compare = Some(modal);
        }

        spawn_execute_compare_sync(&shared, key);

        let expected_dir = local_root.join("empty_logs").join("2026");
        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        while tokio::time::Instant::now() < deadline {
            if expected_dir.is_dir() && shared.open_compare_instance().is_none() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(
            expected_dir.is_dir(),
            "expected empty remote directory to be created locally on Download sync"
        );
        assert!(shared.open_compare_instance().is_none());

        shared.disconnect_instance(key);
        srv.abort();
        let _ = std::fs::remove_dir_all(&base);
    }
}
