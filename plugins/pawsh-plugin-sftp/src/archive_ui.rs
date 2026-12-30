//! Server-side SFTP operation dialogs (Create Symlink, Change Owner UID/GID, Server-Side Copy,
//! Compress Archive `.tar.gz`/`.zip`, and Extract Archive) and async executors.

use crate::ACTIONS;
use crate::i18n::SftpKey;
use crate::state::{SftpInstanceKey, SftpSessionPane, SftpSharedState, SftpUiMsg};
use crate::transfer_ops::format_sftp_error;
use gpui_kit::{
    AnyElement, App, FontWeight, IntoElement, Keystroke, ParentElement, SharedString, Styled, div,
};
use pawsh_core::CoreKey;
use pawsh_ssh::{
    ArchiveFormat, RemoteCopyMethod, SftpDirEntry, TransferCancelToken, detect_archive_format,
    join_remote_path,
};
use pawsh_ui::components::{Banner, Button, ButtonVariant, Chip, Modal, TextInput};
use pawsh_ui::ui_rem;
use pawsh_ui::{
    ControlSize, HostActionSink, IconName, TextEditOutcome, TextEditState, Tone,
    WorkspaceRenderView,
};
use std::rc::Rc;
use std::sync::Arc;

/// Multi-field modal dialog state for SFTP 2.0 server-side remote operations.
#[derive(Clone, Debug)]
pub enum SftpOperationDialog {
    CreateSymlink {
        remote_dir: String,
        link_name: TextEditState,
        target_path: TextEditState,
        focus_field: u8,
        submitting: bool,
        error: Option<String>,
    },
    Chown {
        target_path: String,
        target_name: String,
        uid: TextEditState,
        gid: TextEditState,
        focus_field: u8,
        submitting: bool,
        error: Option<String>,
    },
    CopyRemote {
        src_path: String,
        src_name: String,
        dst_path: TextEditState,
        submitting: bool,
        error: Option<String>,
    },
    CompressArchive {
        remote_dir: String,
        entry_names: Vec<String>,
        archive_name: TextEditState,
        format: ArchiveFormat,
        submitting: bool,
        error: Option<String>,
    },
    ExtractArchive {
        archive_path: String,
        archive_name: String,
        format: ArchiveFormat,
        dest_dir: TextEditState,
        submitting: bool,
        error: Option<String>,
    },
}

impl SftpOperationDialog {
    pub fn new_symlink(remote_dir: String, initial_target: Option<&str>) -> Self {
        Self::CreateSymlink {
            remote_dir,
            link_name: TextEditState::default(),
            target_path: TextEditState::new(initial_target.unwrap_or_default().to_string()),
            focus_field: 0,
            submitting: false,
            error: None,
        }
    }

    pub fn new_chown(entry: &SftpDirEntry) -> Self {
        let uid = entry.metadata.uid.map_or_default(|u| u.to_string());
        let gid = entry.metadata.gid.map_or_default(|g| g.to_string());
        Self::Chown {
            target_path: entry.path.clone(),
            target_name: entry.name.clone(),
            uid: TextEditState::new(uid),
            gid: TextEditState::new(gid),
            focus_field: 0,
            submitting: false,
            error: None,
        }
    }

    pub fn new_copy_remote(entry: &SftpDirEntry) -> Self {
        let suggested = pawsh_ssh::generate_renamed_candidate(&entry.path, 1);
        Self::CopyRemote {
            src_path: entry.path.clone(),
            src_name: entry.name.clone(),
            dst_path: TextEditState::new(suggested),
            submitting: false,
            error: None,
        }
    }

    pub fn new_compress(remote_dir: String, entry: &SftpDirEntry) -> Self {
        let format = ArchiveFormat::TarGz;
        let initial_name = format.ensure_extension(&entry.name);
        Self::CompressArchive {
            remote_dir,
            entry_names: vec![entry.name.clone()],
            archive_name: TextEditState::new(initial_name),
            format,
            submitting: false,
            error: None,
        }
    }

    pub fn new_extract(remote_dir: String, entry: &SftpDirEntry) -> Option<Self> {
        let format = detect_archive_format(&entry.name)?;
        Some(Self::ExtractArchive {
            archive_path: entry.path.clone(),
            archive_name: entry.name.clone(),
            format,
            dest_dir: TextEditState::new(remote_dir),
            submitting: false,
            error: None,
        })
    }

    pub fn field_count(&self) -> u8 {
        match self {
            Self::CreateSymlink { .. } | Self::Chown { .. } => 2,
            Self::CopyRemote { .. }
            | Self::CompressArchive { .. }
            | Self::ExtractArchive { .. } => 1,
        }
    }

    pub fn focus_field(&self) -> u8 {
        match self {
            Self::CreateSymlink { focus_field, .. } | Self::Chown { focus_field, .. } => {
                *focus_field
            }
            Self::CopyRemote { .. }
            | Self::CompressArchive { .. }
            | Self::ExtractArchive { .. } => 0,
        }
    }

    pub fn set_focus_field(&mut self, field: u8) {
        let clamped = field.min(self.field_count().saturating_sub(1));
        match self {
            Self::CreateSymlink { focus_field, .. } | Self::Chown { focus_field, .. } => {
                *focus_field = clamped;
            }
            Self::CopyRemote { .. }
            | Self::CompressArchive { .. }
            | Self::ExtractArchive { .. } => {}
        }
    }

    pub fn cycle_focus(&mut self, reverse: bool) {
        let count = self.field_count();
        if count <= 1 {
            return;
        }
        let cur = self.focus_field();
        let next = if reverse {
            (cur + count - 1) % count
        } else {
            (cur + 1) % count
        };
        self.set_focus_field(next);
    }

    pub fn set_archive_format(&mut self, next_format: ArchiveFormat) {
        if let Self::CompressArchive {
            archive_name,
            format,
            ..
        } = self
        {
            let cur = archive_name.text().trim().to_string();
            let stem = strip_archive_ext(&cur);
            *format = next_format;
            if !stem.is_empty() {
                *archive_name = TextEditState::new(next_format.ensure_extension(stem));
            }
        }
    }

    pub fn active_edit(&self) -> &TextEditState {
        match self {
            Self::CreateSymlink {
                link_name,
                target_path,
                focus_field,
                ..
            } => {
                if *focus_field == 0 {
                    link_name
                } else {
                    target_path
                }
            }
            Self::Chown {
                uid,
                gid,
                focus_field,
                ..
            } => {
                if *focus_field == 0 {
                    uid
                } else {
                    gid
                }
            }
            Self::CopyRemote { dst_path, .. } => dst_path,
            Self::CompressArchive { archive_name, .. } => archive_name,
            Self::ExtractArchive { dest_dir, .. } => dest_dir,
        }
    }

    pub fn active_edit_mut(&mut self) -> &mut TextEditState {
        match self {
            Self::CreateSymlink {
                link_name,
                target_path,
                focus_field,
                ..
            } => {
                if *focus_field == 0 {
                    link_name
                } else {
                    target_path
                }
            }
            Self::Chown {
                uid,
                gid,
                focus_field,
                ..
            } => {
                if *focus_field == 0 {
                    uid
                } else {
                    gid
                }
            }
            Self::CopyRemote { dst_path, .. } => dst_path,
            Self::CompressArchive { archive_name, .. } => archive_name,
            Self::ExtractArchive { dest_dir, .. } => dest_dir,
        }
    }

    pub fn set_selection(&mut self, field: u8, anchor: Option<usize>, cursor: usize) {
        self.set_focus_field(field);
        self.active_edit_mut().set_selection(anchor, cursor);
    }

    pub fn handle_keystroke(&mut self, keystroke: &Keystroke, cx: &mut App) -> TextEditOutcome {
        self.active_edit_mut()
            .handle_keystroke(keystroke, cx, false)
    }

    pub fn insert_text(&mut self, text: &str) {
        self.active_edit_mut().insert_single_line(text);
    }

    pub fn backspace(&mut self) {
        self.active_edit_mut().backspace();
    }

    pub fn clear_active(&mut self) {
        self.active_edit_mut().clear();
    }

    pub fn copy_selection(&self) -> Option<String> {
        self.active_edit().copy_text(false)
    }

    pub fn set_submitting(&mut self, flag: bool, err: Option<String>) {
        match self {
            Self::CreateSymlink {
                submitting, error, ..
            }
            | Self::Chown {
                submitting, error, ..
            }
            | Self::CopyRemote {
                submitting, error, ..
            }
            | Self::CompressArchive {
                submitting, error, ..
            }
            | Self::ExtractArchive {
                submitting, error, ..
            } => {
                *submitting = flag;
                *error = err;
            }
        }
    }

    pub fn is_submitting(&self) -> bool {
        match self {
            Self::CreateSymlink { submitting, .. }
            | Self::Chown { submitting, .. }
            | Self::CopyRemote { submitting, .. }
            | Self::CompressArchive { submitting, .. }
            | Self::ExtractArchive { submitting, .. } => *submitting,
        }
    }

    pub fn error(&self) -> Option<&str> {
        match self {
            Self::CreateSymlink { error, .. }
            | Self::Chown { error, .. }
            | Self::CopyRemote { error, .. }
            | Self::CompressArchive { error, .. }
            | Self::ExtractArchive { error, .. } => error.as_deref(),
        }
    }
}

fn strip_archive_ext(name: &str) -> &str {
    let lower = name.to_ascii_lowercase();
    for ext in [".tar.gz", ".tgz", ".zip"] {
        if lower.ends_with(ext) && name.len() > ext.len() {
            return &name[..name.len() - ext.len()];
        }
    }
    name
}

/// Validates and submits the active [`SftpOperationDialog`] on Tokio.
pub(crate) fn spawn_submit_operation_dialog(shared: &Arc<SftpSharedState>, key: SftpInstanceKey) {
    let Some((client, dialog)) = shared.begin_operation_dialog_submit(key) else {
        return;
    };

    let shared_clone = Arc::clone(shared);
    shared.tokio_handle().spawn(async move {
        let outcome: Result<String, String> = match dialog {
            SftpOperationDialog::CreateSymlink {
                remote_dir,
                link_name,
                target_path,
                ..
            } => {
                let raw_link = link_name.text().trim().to_string();
                let target = target_path.text().trim().to_string();
                if raw_link.is_empty() || target.is_empty() {
                    Err(pawsh_core::global_i18n()
                        .msg(SftpKey::ErrorSymlinkFieldsRequired)
                        .into_owned())
                } else {
                    let link_full = if raw_link.starts_with('/') {
                        raw_link.clone()
                    } else {
                        join_remote_path(&remote_dir, &raw_link)
                    };
                    client
                        .symlink(&link_full, &target)
                        .await
                        .map(|()| {
                            pawsh_core::global_i18n()
                                .fmt(SftpKey::notice_symlink_created(&raw_link, &target))
                        })
                        .map_err(|e| format_sftp_error(&e))
                }
            }
            SftpOperationDialog::Chown {
                target_path,
                target_name,
                uid,
                gid,
                ..
            } => {
                let uid_str = uid.text().trim();
                let gid_str = gid.text().trim();
                match (uid_str.parse::<u32>(), gid_str.parse::<u32>()) {
                    (Ok(uid_val), Ok(gid_val)) => client
                        .chown(&target_path, uid_val, gid_val)
                        .await
                        .map(|()| {
                            pawsh_core::global_i18n().fmt(SftpKey::notice_chown(
                                &target_name,
                                uid_val,
                                gid_val,
                            ))
                        })
                        .map_err(|e| format_sftp_error(&e)),
                    _ => Err(pawsh_core::global_i18n()
                        .msg(SftpKey::ErrorInvalidUidGid)
                        .into_owned()),
                }
            }
            SftpOperationDialog::CopyRemote {
                src_path, dst_path, ..
            } => {
                let dst = dst_path.text().trim().to_string();
                if dst.is_empty() {
                    Err(pawsh_core::global_i18n()
                        .msg(SftpKey::ErrorCopyDestRequired)
                        .into_owned())
                } else {
                    let cancel = TransferCancelToken::new();
                    client
                        .copy_remote(&src_path, &dst, &cancel)
                        .await
                        .map(|res| {
                            let method = match res.method {
                                RemoteCopyMethod::CopyDataExtension => "copy-data",
                                RemoteCopyMethod::SshExecFallback => "SSH exec",
                            };
                            pawsh_core::global_i18n().fmt(SftpKey::notice_copied(&dst, method))
                        })
                        .map_err(|e| format_sftp_error(&e))
                }
            }
            SftpOperationDialog::CompressArchive {
                remote_dir,
                entry_names,
                archive_name,
                format,
                ..
            } => {
                let name = archive_name.text().trim().to_string();
                if name.is_empty() {
                    Err(pawsh_core::global_i18n()
                        .msg(SftpKey::ErrorArchiveNameRequired)
                        .into_owned())
                } else {
                    client
                        .compress_remote(format, &remote_dir, &name, &entry_names, None)
                        .await
                        .map(|res| {
                            pawsh_core::global_i18n()
                                .fmt(SftpKey::notice_archived(&res.target_path))
                        })
                        .map_err(|e| format_sftp_error(&e))
                }
            }
            SftpOperationDialog::ExtractArchive {
                archive_path,
                format,
                dest_dir,
                ..
            } => {
                let dest = dest_dir.text().trim().to_string();
                if dest.is_empty() {
                    Err(pawsh_core::global_i18n()
                        .msg(SftpKey::ErrorExtractDestRequired)
                        .into_owned())
                } else {
                    client
                        .extract_remote(&archive_path, &dest, Some(format), None)
                        .await
                        .map(|res| {
                            pawsh_core::global_i18n()
                                .fmt(SftpKey::notice_extracted(&res.target_path))
                        })
                        .map_err(|e| format_sftp_error(&e))
                }
            }
        };

        shared_clone.finish_operation_dialog_submit(key, outcome);
    });
}

fn dispatch(
    sink: &HostActionSink,
    msg: SftpUiMsg,
) -> impl Fn(&mut gpui_kit::Window, &mut App) + 'static {
    let sink = Rc::clone(sink);
    move |window, cx| {
        sink(ACTIONS.message(msg.clone()), window, cx);
    }
}

impl SftpSharedState {
    pub fn open_operation_dialog_instance(&self) -> Option<SftpInstanceKey> {
        self.instances
            .read()
            .iter()
            .find_map(|(&k, p)| p.snap.operation_dialog.is_some().then_some(k))
    }

    pub fn open_operation_dialog(&self, key: SftpInstanceKey, dialog: SftpOperationDialog) {
        {
            let mut guard = self.instances.write();
            let cfg = self.config.read().clone();
            let pane = guard
                .entry(key)
                .or_insert_with(|| SftpSessionPane::new(key, &cfg));
            pane.snap.operation_dialog = Some(dialog);
            Self::refresh_open_modal_flag(&guard, &self.has_open_modal);
        }
        self.bump_revision();
    }

    pub fn close_operation_dialog(&self, key: SftpInstanceKey) {
        {
            let mut guard = self.instances.write();
            if let Some(pane) = guard.get_mut(&key) {
                pane.snap.operation_dialog = None;
            }
            Self::refresh_open_modal_flag(&guard, &self.has_open_modal);
        }
        self.bump_revision();
    }

    pub fn mutate_operation_dialog(
        &self,
        key: SftpInstanceKey,
        f: impl FnOnce(&mut SftpOperationDialog) -> bool,
    ) -> bool {
        let changed = {
            let mut guard = self.instances.write();
            guard
                .get_mut(&key)
                .and_then(|pane| pane.snap.operation_dialog.as_mut())
                .is_some_and(f)
        };
        if changed {
            self.bump_revision();
        }
        changed
    }

    pub(crate) fn begin_operation_dialog_submit(
        &self,
        key: SftpInstanceKey,
    ) -> Option<(Arc<pawsh_ssh::SftpClient>, SftpOperationDialog)> {
        let mut guard = self.instances.write();
        let pane = guard.get_mut(&key)?;
        let client = pane.client.clone()?;
        let dlg = pane.snap.operation_dialog.as_mut()?;
        if dlg.is_submitting() {
            return None;
        }
        dlg.set_submitting(true, None);
        let cloned = dlg.clone();
        drop(guard);
        self.bump_revision();
        Some((client, cloned))
    }

    pub(crate) fn finish_operation_dialog_submit(
        self: &Arc<Self>,
        key: SftpInstanceKey,
        res: Result<String, String>,
    ) {
        let ok = res.is_ok();
        {
            let mut guard = self.instances.write();
            if let Some(pane) = guard.get_mut(&key) {
                match res {
                    Ok(notice) => {
                        pane.snap.operation_dialog = None;
                        pane.snap.status_banner = Some((false, notice));
                    }
                    Err(err) => {
                        if let Some(ref mut dlg) = pane.snap.operation_dialog {
                            dlg.set_submitting(false, Some(err.clone()));
                        }
                        pane.snap.status_banner = Some((true, err));
                    }
                }
            }
            Self::refresh_open_modal_flag(&guard, &self.has_open_modal);
        }
        if ok {
            self.spawn_refresh_remote(key);
        }
        self.bump_revision();
    }
}

/// Renders the active [`SftpOperationDialog`] modal overlay.
pub fn render_operation_dialog(
    key: SftpInstanceKey,
    dialog: &SftpOperationDialog,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();
    let slug = key.id_slug();
    let submitting = dialog.is_submitting();

    let (title, subtitle, icon, primary_label) = match dialog {
        SftpOperationDialog::CreateSymlink { remote_dir, .. } => (
            view.msg(SftpKey::DialogSymlinkTitle),
            remote_dir.clone(),
            IconName::FileSymlink,
            view.msg(SftpKey::ActionCreateSymlink),
        ),
        SftpOperationDialog::Chown {
            target_path,
            target_name,
            ..
        } => (
            view.msg(SftpKey::DialogChownTitle),
            format!("{target_name} · {target_path}"),
            IconName::Users,
            view.msg(SftpKey::ActionChown),
        ),
        SftpOperationDialog::CopyRemote {
            src_path, src_name, ..
        } => (
            view.msg(SftpKey::DialogCopyTitle),
            format!("{src_name} · {src_path}"),
            IconName::Copy,
            view.msg(SftpKey::ActionCopyRemote),
        ),
        SftpOperationDialog::CompressArchive {
            remote_dir,
            entry_names,
            ..
        } => (
            view.msg(SftpKey::DialogArchiveTitle),
            format!("{} ({})", remote_dir, entry_names.join(", ")),
            IconName::Package,
            view.msg(SftpKey::ActionCompress),
        ),
        SftpOperationDialog::ExtractArchive {
            archive_path,
            archive_name,
            ..
        } => (
            view.msg(SftpKey::DialogExtractTitle),
            format!("{archive_name} · {archive_path}"),
            IconName::Package,
            view.msg(SftpKey::ActionExtract),
        ),
    };

    let dialog_focus_allowed =
        !view.settings_open && view.active_overlay.is_none() && view.active_popover.is_none();

    let make_field = |field_idx: u8,
                      id_suffix: &str,
                      label: SharedString,
                      placeholder: SharedString,
                      state: &TextEditState,
                      focused: bool| {
        let sel_sink = Rc::clone(sink);
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(ui_rem(4.0))
            .child(
                div()
                    .text_size(ui_rem(11.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.text_muted)
                    .child(label),
            )
            .child(
                TextInput::from_state(format!("sftp-{slug}-op-{id_suffix}"), state, ct)
                    .placeholder(placeholder)
                    .focused(focused && dialog_focus_allowed)
                    .size(ControlSize::Sm)
                    .motion(motion)
                    .on_selection_change(move |anchor, cursor, window, cx| {
                        sel_sink(
                            ACTIONS.message(SftpUiMsg::SetOperationDialogSelection {
                                key,
                                field: field_idx,
                                anchor,
                                cursor,
                            }),
                            window,
                            cx,
                        );
                    }),
            )
    };

    let mut form = div().w_full().flex().flex_col().gap(ui_rem(10.0));
    match dialog {
        SftpOperationDialog::CreateSymlink {
            link_name,
            target_path,
            focus_field,
            ..
        } => {
            form = form
                .child(make_field(
                    0,
                    "sym-link",
                    view.msg(SftpKey::DialogSymlinkLinkLabel),
                    view.msg(SftpKey::DialogSymlinkLinkPlaceholder),
                    link_name,
                    *focus_field == 0,
                ))
                .child(make_field(
                    1,
                    "sym-target",
                    view.msg(SftpKey::DialogSymlinkTargetLabel),
                    view.msg(SftpKey::DialogSymlinkTargetPlaceholder),
                    target_path,
                    *focus_field == 1,
                ));
        }
        SftpOperationDialog::Chown {
            uid,
            gid,
            focus_field,
            ..
        } => {
            form = form.child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .gap(ui_rem(10.0))
                    .child(div().flex_1().min_w(ui_rem(140.0)).child(make_field(
                        0,
                        "chown-uid",
                        view.msg(SftpKey::DialogChownUidLabel),
                        SharedString::new_static("1000"),
                        uid,
                        *focus_field == 0,
                    )))
                    .child(div().flex_1().min_w(ui_rem(140.0)).child(make_field(
                        1,
                        "chown-gid",
                        view.msg(SftpKey::DialogChownGidLabel),
                        SharedString::new_static("1000"),
                        gid,
                        *focus_field == 1,
                    ))),
            );
        }
        SftpOperationDialog::CopyRemote { dst_path, .. } => {
            form = form.child(make_field(
                0,
                "copy-dst",
                view.msg(SftpKey::DialogCopyDstLabel),
                view.msg(SftpKey::DialogCopyDstPlaceholder),
                dst_path,
                true,
            ));
        }
        SftpOperationDialog::CompressArchive {
            archive_name,
            format,
            ..
        } => {
            form = form
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .gap(ui_rem(6.0))
                        .child(
                            div()
                                .text_size(ui_rem(11.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.text_muted)
                                .child(view.msg(SftpKey::DialogArchiveFormatLabel)),
                        )
                        .child(
                            Chip::new(format!("sftp-{slug}-op-fmt-tgz"), ".tar.gz", ct)
                                .size(ControlSize::Xs)
                                .active(*format == ArchiveFormat::TarGz)
                                .motion(motion)
                                .on_click(dispatch(
                                    sink,
                                    SftpUiMsg::SetArchiveDialogFormat {
                                        key,
                                        format: ArchiveFormat::TarGz,
                                    },
                                )),
                        )
                        .child(
                            Chip::new(format!("sftp-{slug}-op-fmt-zip"), ".zip", ct)
                                .size(ControlSize::Xs)
                                .active(*format == ArchiveFormat::Zip)
                                .motion(motion)
                                .on_click(dispatch(
                                    sink,
                                    SftpUiMsg::SetArchiveDialogFormat {
                                        key,
                                        format: ArchiveFormat::Zip,
                                    },
                                )),
                        ),
                )
                .child(make_field(
                    0,
                    "arch-name",
                    view.msg(SftpKey::DialogArchiveNameLabel),
                    view.msg(SftpKey::DialogArchiveNamePlaceholder),
                    archive_name,
                    true,
                ));
        }
        SftpOperationDialog::ExtractArchive { dest_dir, .. } => {
            form = form.child(make_field(
                0,
                "extract-dest",
                view.msg(SftpKey::DialogExtractDestLabel),
                view.msg(SftpKey::PlaceholderRemotePath),
                dest_dir,
                true,
            ));
        }
    }

    if let Some(err) = dialog.error() {
        form = form.child(
            Banner::new(format!("sftp-{slug}-op-err"), err.to_string(), ct)
                .tone(Tone::Danger)
                .icon(IconName::AlertCircle)
                .motion(motion),
        );
    }

    let footer = div()
        .w_full()
        .flex()
        .items_center()
        .justify_end()
        .gap(ui_rem(8.0))
        .child(
            Button::new(
                format!("sftp-{slug}-op-cancel"),
                view.msg(CoreKey::CommonCancel),
                ct,
            )
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Sm)
            .disabled(submitting)
            .motion(motion)
            .on_click(dispatch(sink, SftpUiMsg::CloseOperationDialog(key))),
        )
        .child(
            Button::new(format!("sftp-{slug}-op-submit"), primary_label, ct)
                .variant(ButtonVariant::Primary)
                .size(ControlSize::Sm)
                .disabled(submitting)
                .motion(motion)
                .on_click(dispatch(sink, SftpUiMsg::SubmitOperationDialog(key))),
        );

    Modal::new(format!("sftp-{slug}-op-dialog"), ct)
        .width(480.0)
        .max_height(460.0)
        .scrollable(true)
        .title(title)
        .subtitle(subtitle)
        .icon(icon)
        .close_icon(IconName::Close)
        .motion(motion)
        .on_dismiss(dispatch(sink, SftpUiMsg::CloseOperationDialog(key)))
        .footer(footer)
        .child(form)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_ssh::{SftpFileKind, SftpMetadata};

    #[test]
    fn operation_dialog_cycles_focus_and_switches_archive_extension() {
        let mut sym = SftpOperationDialog::new_symlink("/srv".to_string(), Some("/srv/target"));
        assert_eq!(sym.focus_field(), 0);
        sym.insert_text("current");
        assert_eq!(sym.active_edit().text(), "current");
        sym.cycle_focus(false);
        assert_eq!(sym.focus_field(), 1);
        assert_eq!(sym.active_edit().text(), "/srv/target");
        sym.cycle_focus(true);
        assert_eq!(sym.focus_field(), 0);

        let entry = SftpDirEntry {
            name: "logs".to_string(),
            path: "/var/logs".to_string(),
            longname: String::new(),
            metadata: SftpMetadata {
                kind: SftpFileKind::Directory,
                size: 0,
                permissions: 0o755,
                uid: Some(1000),
                gid: Some(1000),
                mtime: None,
                atime: None,
            },
        };
        let mut arch = SftpOperationDialog::new_compress("/var".to_string(), &entry);
        assert_eq!(arch.active_edit().text(), "logs.tar.gz");
        arch.set_archive_format(ArchiveFormat::Zip);
        assert_eq!(arch.active_edit().text(), "logs.zip");
        arch.set_archive_format(ArchiveFormat::TarGz);
        assert_eq!(arch.active_edit().text(), "logs.tar.gz");
    }

    #[test]
    fn operation_dialog_validation_errors_are_bilingual_en_and_zh_cn() {
        use pawsh_core::{Locale, MessageKey};

        let keys = [
            SftpKey::ErrorNotConnected,
            SftpKey::ErrorInvalidUidGid,
            SftpKey::ErrorSymlinkFieldsRequired,
            SftpKey::ErrorCopyDestRequired,
            SftpKey::ErrorArchiveNameRequired,
            SftpKey::ErrorExtractDestRequired,
        ];
        for key in keys {
            let en = key.resolve_static(Locale::En);
            let zh = key.resolve_static(Locale::ZhCn);
            assert_ne!(en, "");
            assert_ne!(zh, "");
            assert_ne!(en, zh, "expected distinct zh-CN translation for {key:?}");
        }
    }
}
