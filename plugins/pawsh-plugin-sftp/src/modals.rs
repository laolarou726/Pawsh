//! SFTP overlays and accessory panels:
//! - Bilingual Transfer Conflict Modal (`Overwrite`, `Overwrite if Newer`, `Rename`, `Skip`, `Apply to all`)
//! - Built-in Lightweight Remote File Preview & Quick-Edit Modal (text/code/log/image)
//! - Recursive Remote Search panel (`pawsh_ssh::search_remote`)
//! - Per-host pinned directory Bookmarks bar
//! - Active External Remote Edit status strip (`pawsh_ssh::RemoteFileEditSession`)
//! - GPUI Drag-Out Download preview view & Drawer dropzone

use crate::PLUGIN_ID;
use crate::conflict::ConflictPromptSnapshot;
use crate::preview::{PreviewContentKind, RemotePreviewState};
use crate::state::{
    ActiveRemoteEditSnapshot, RemoteDragPayload, RemoteEditSyncStatus, SftpActiveInput,
    SftpInstanceSnapshot, SftpUiMsg,
};
use crate::transfers::{TransferDirection, format_bytes, format_mtime, format_permissions_octal};
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, MouseButton, ObjectFit,
    ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, StyledImage, Window,
    div, img, px,
};
use pawsh_plugin_api::HostAction;
use pawsh_ssh::{SftpDirEntry, SftpFileKind, TransferConflictPolicy};
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, Checkbox, Chip, EmptyState, IconButton, Modal,
};
use pawsh_ui::motion::SmoothScrollExt;
use pawsh_ui::{
    ControlSize, HostActionSink, ICON_SM, IconName, ResolvedTheme, Tone, WorkspaceRenderView,
    render_icon,
};
use std::rc::Rc;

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

fn dispatch(
    sink: &HostActionSink,
    msg: SftpUiMsg,
) -> impl Fn(&mut Window, &mut gpui::App) + 'static {
    let sink = Rc::clone(sink);
    move |window, cx| {
        sink(
            HostAction::plugin_message(PLUGIN_ID, msg.clone()),
            window,
            cx,
        );
    }
}

/// Floating GPUI drag preview rendered while dragging a remote file or folder out of SFTP.
pub struct RemoteDragPreviewView {
    label: String,
    size_label: String,
    is_dir: bool,
    bg: gpui::Hsla,
    border: gpui::Hsla,
    fg: gpui::Hsla,
    accent: gpui::Hsla,
}

impl RemoteDragPreviewView {
    pub fn from_payload(payload: &RemoteDragPayload, theme: &ResolvedTheme) -> Self {
        let count = payload.entries.len();
        let first_name = payload.primary_name();
        let label = if count <= 1 {
            first_name.to_string()
        } else {
            format!("{first_name} (+{})", count - 1)
        };
        let is_dir = payload
            .entries
            .first()
            .is_some_and(|e| e.metadata.kind == SftpFileKind::Directory);
        let size_label = if is_dir {
            "DIR".to_string()
        } else {
            format_bytes(payload.total_bytes())
        };
        Self {
            label,
            size_label,
            is_dir,
            bg: theme.elevated,
            border: theme.accent,
            fg: theme.text,
            accent: theme.accent,
        }
    }
}

impl Render for RemoteDragPreviewView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let icon = if self.is_dir {
            IconName::Folder
        } else {
            IconName::Download
        };
        div()
            .px(px(10.0))
            .py(px(6.0))
            .rounded(px(8.0))
            .bg(self.bg)
            .border_1()
            .border_color(self.border)
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(render_icon(icon, 13.0, self.accent))
            .child(
                div()
                    .max_w(px(220.0))
                    .text_size(px(11.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(self.fg)
                    .truncate()
                    .child(SharedString::from(self.label.clone())),
            )
            .child(
                div()
                    .font_family(platform_mono_font())
                    .text_size(px(10.0))
                    .text_color(self.accent)
                    .child(SharedString::from(self.size_label.clone())),
            )
    }
}

/// Renders the per-host pinned directory bookmarks strip when connected and bookmarks exist.
pub fn render_bookmarks_bar(
    snap: &SftpInstanceSnapshot,
    compact: bool,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> Option<AnyElement> {
    if !snap.connection.is_connected() || snap.bookmarks.is_empty() {
        return None;
    }
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();
    let key = snap.key;
    let slug = key.id_slug();

    let mut chips = div()
        .id(SharedString::from(format!("sftp-{slug}-bm-scroll")))
        .flex_1()
        .min_w_0()
        .overflow_x_scroll()
        .flex()
        .items_center()
        .gap(px(5.0))
        .smooth_scroll();

    for (idx, bm) in snap.bookmarks.iter().enumerate() {
        let is_current = snap.remote_dir == bm.path;
        let bm_id = bm.id.clone();
        let bm_label = bm.label.clone();
        let bm_path = bm.path.clone();

        let chip_group = div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(2.0))
            .child(
                Chip::new(format!("sftp-{slug}-bm-{idx}"), bm.label.clone(), ct)
                    .size(ControlSize::Xs)
                    .icon(IconName::Star)
                    .active(is_current)
                    .max_width(if compact { 120.0 } else { 150.0 })
                    .tooltip(bm.path.clone())
                    .motion(motion)
                    .on_click(dispatch(
                        sink,
                        SftpUiMsg::JumpToBookmark { key, path: bm_path },
                    )),
            )
            .child(
                IconButton::new(format!("sftp-{slug}-bm-ren-{idx}"), IconName::Edit, ct)
                    .box_size(18.0)
                    .icon_size(10.0)
                    .tooltip(view.t("sftp.tooltip.rename_bookmark").into_owned())
                    .motion(motion)
                    .on_click(dispatch(
                        sink,
                        SftpUiMsg::FocusInput {
                            key,
                            input: SftpActiveInput::RenameBookmark {
                                bookmark_id: bm_id.clone(),
                                current_label: bm_label.clone(),
                            },
                            initial: bm_label,
                        },
                    )),
            )
            .child(
                IconButton::new(format!("sftp-{slug}-bm-del-{idx}"), IconName::Close, ct)
                    .box_size(18.0)
                    .icon_size(10.0)
                    .danger_hover(true)
                    .tooltip(view.t("sftp.tooltip.remove_bookmark").into_owned())
                    .motion(motion)
                    .on_click(dispatch(
                        sink,
                        SftpUiMsg::RemoveBookmark {
                            key,
                            bookmark_id: bm_id,
                        },
                    )),
            );

        chips = chips.child(chip_group);
    }

    Some(
        div()
            .w_full()
            .flex_shrink_0()
            .px(px(if compact { 8.0 } else { 12.0 }))
            .py(px(4.0))
            .bg(theme.control_bg)
            .border_b_1()
            .border_color(theme.divider_hairline)
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(10.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.text_muted)
                    .child(view.t("sftp.bookmarks.title").into_owned()),
            )
            .child(chips)
            .into_any_element(),
    )
}

/// Renders active external [`pawsh_ssh::RemoteFileEditSession`] watchers with Sync / Force / Done controls.
pub fn render_active_edits_strip(
    snap: &SftpInstanceSnapshot,
    compact: bool,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> Option<AnyElement> {
    if snap.active_edits.is_empty() {
        return None;
    }
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();
    let key = snap.key;
    let slug = key.id_slug();

    let mut stack = div()
        .w_full()
        .flex_shrink_0()
        .px(px(if compact { 8.0 } else { 12.0 }))
        .py(px(5.0))
        .bg(theme.elevated)
        .border_b_1()
        .border_color(theme.divider_hairline)
        .flex()
        .flex_col()
        .gap(px(4.0));

    for edit in &snap.active_edits {
        stack = stack.child(render_single_edit_row(
            edit, key, &slug, view, sink, theme, ct, motion,
        ));
    }

    Some(stack.into_any_element())
}

#[allow(clippy::too_many_arguments)]
fn render_single_edit_row(
    edit: &ActiveRemoteEditSnapshot,
    key: crate::state::SftpInstanceKey,
    slug: &str,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
    theme: &ResolvedTheme,
    ct: &pawsh_ui::ComponentTheme,
    motion: pawsh_ui::motion::MotionPolicy,
) -> AnyElement {
    let (tone, label, is_conflict) = match &edit.status {
        RemoteEditSyncStatus::Watching => (
            Tone::Accent,
            view.t_args("sftp.edit.watching", &[("name", &edit.file_name)]),
            false,
        ),
        RemoteEditSyncStatus::Uploading => (
            Tone::Warning,
            view.t_args("sftp.edit.uploading", &[("name", &edit.file_name)]),
            false,
        ),
        RemoteEditSyncStatus::Synced { .. } => (
            Tone::Success,
            view.t_args("sftp.edit.synced", &[("name", &edit.file_name)]),
            false,
        ),
        RemoteEditSyncStatus::Conflict { .. } => (
            Tone::Danger,
            view.t_args("sftp.edit.conflict", &[("name", &edit.file_name)]),
            true,
        ),
        RemoteEditSyncStatus::Error(err) => {
            (Tone::Danger, format!("{}: {err}", edit.file_name), false)
        }
    };

    let mut actions = div().flex_shrink_0().flex().items_center().gap(px(4.0));

    if is_conflict {
        actions = actions.child(
            Button::new(
                format!("sftp-{slug}-edit-force-{}", edit.id.0),
                view.t("sftp.edit.force_upload").into_owned(),
                ct,
            )
            .variant(ButtonVariant::DangerOutline)
            .size(ControlSize::Xs)
            .motion(motion)
            .on_click(dispatch(
                sink,
                SftpUiMsg::SyncRemoteEdit {
                    key,
                    edit_id: edit.id,
                    force_overwrite: true,
                },
            )),
        );
    } else {
        actions = actions.child(
            Button::new(
                format!("sftp-{slug}-edit-sync-{}", edit.id.0),
                view.t("sftp.edit.sync_now").into_owned(),
                ct,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Xs)
            .motion(motion)
            .on_click(dispatch(
                sink,
                SftpUiMsg::SyncRemoteEdit {
                    key,
                    edit_id: edit.id,
                    force_overwrite: false,
                },
            )),
        );
    }

    actions = actions.child(
        Button::new(
            format!("sftp-{slug}-edit-close-{}", edit.id.0),
            view.t("sftp.edit.close_session").into_owned(),
            ct,
        )
        .variant(ButtonVariant::Ghost)
        .size(ControlSize::Xs)
        .motion(motion)
        .on_click(dispatch(
            sink,
            SftpUiMsg::CloseRemoteEdit {
                key,
                edit_id: edit.id,
            },
        )),
    );

    div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(6.0))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(Badge::new(label, ct).tone(tone).size(ControlSize::Xs))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .font_family(platform_mono_font())
                        .text_size(px(10.0))
                        .text_color(theme.text_muted)
                        .truncate()
                        .child(SharedString::from(edit.remote_path.clone())),
                ),
        )
        .child(actions)
        .into_any_element()
}

/// Renders the collapsible Remote Search bar and scrollable results panel (`pawsh_ssh::search_remote`).
pub fn render_remote_search_panel(
    snap: &SftpInstanceSnapshot,
    compact: bool,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> Option<AnyElement> {
    if !snap.connection.is_connected() || !snap.remote_search.open {
        return None;
    }
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();
    let key = snap.key;
    let slug = key.id_slug();
    let rs = &snap.remote_search;

    let name_label = if rs.filename_query.is_empty() {
        view.t("sftp.rsearch.filename_btn").into_owned()
    } else {
        rs.filename_query.clone()
    };
    let content_label = if rs.content_query.is_empty() {
        view.t("sftp.rsearch.content_btn").into_owned()
    } else {
        rs.content_query.clone()
    };

    let controls = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(5.0))
        .child(
            Chip::new(format!("sftp-{slug}-rsearch-name"), name_label, ct)
                .size(ControlSize::Xs)
                .icon(IconName::Search)
                .active(!rs.filename_query.is_empty())
                .max_width(if compact { 120.0 } else { 180.0 })
                .tooltip(view.t("sftp.placeholder.remote_search_name").into_owned())
                .motion(motion)
                .on_click(dispatch(
                    sink,
                    SftpUiMsg::FocusInput {
                        key,
                        input: SftpActiveInput::RemoteSearchFilename,
                        initial: rs.filename_query.clone(),
                    },
                )),
        )
        .child(
            Chip::new(format!("sftp-{slug}-rsearch-grep"), content_label, ct)
                .size(ControlSize::Xs)
                .icon(IconName::Type)
                .active(!rs.content_query.is_empty())
                .max_width(if compact { 120.0 } else { 180.0 })
                .tooltip(
                    view.t("sftp.placeholder.remote_search_content")
                        .into_owned(),
                )
                .motion(motion)
                .on_click(dispatch(
                    sink,
                    SftpUiMsg::FocusInput {
                        key,
                        input: SftpActiveInput::RemoteSearchContent,
                        initial: rs.content_query.clone(),
                    },
                )),
        )
        .child(
            Chip::new(
                format!("sftp-{slug}-rsearch-mode"),
                view.t(rs.mode.i18n_key()).into_owned(),
                ct,
            )
            .size(ControlSize::Xs)
            .motion(motion)
            .on_click(dispatch(sink, SftpUiMsg::CycleRemoteSearchMode(key))),
        )
        .child(
            Chip::new(
                format!("sftp-{slug}-rsearch-case"),
                view.t("sftp.rsearch.case_sensitive").into_owned(),
                ct,
            )
            .size(ControlSize::Xs)
            .active(rs.case_sensitive)
            .motion(motion)
            .on_click(dispatch(sink, SftpUiMsg::ToggleRemoteSearchCase(key))),
        )
        .child(
            Chip::new(
                format!("sftp-{slug}-rsearch-hidden"),
                view.t("sftp.rsearch.hidden").into_owned(),
                ct,
            )
            .size(ControlSize::Xs)
            .active(rs.include_hidden)
            .motion(motion)
            .on_click(dispatch(sink, SftpUiMsg::ToggleRemoteSearchHidden(key))),
        )
        .child(if rs.searching {
            Button::new(
                format!("sftp-{slug}-rsearch-stop"),
                view.t("sftp.rsearch.stop").into_owned(),
                ct,
            )
            .variant(ButtonVariant::DangerOutline)
            .size(ControlSize::Xs)
            .motion(motion)
            .on_click(dispatch(sink, SftpUiMsg::CancelRemoteSearch(key)))
        } else {
            Button::new(
                format!("sftp-{slug}-rsearch-run"),
                view.t("sftp.rsearch.run").into_owned(),
                ct,
            )
            .variant(ButtonVariant::Primary)
            .size(ControlSize::Xs)
            .disabled(rs.filename_query.trim().is_empty() && rs.content_query.trim().is_empty())
            .motion(motion)
            .on_click(dispatch(sink, SftpUiMsg::RunRemoteSearch(key)))
        })
        .child(
            IconButton::new(format!("sftp-{slug}-rsearch-close"), IconName::Close, ct)
                .box_size(20.0)
                .icon_size(11.0)
                .motion(motion)
                .on_click(dispatch(sink, SftpUiMsg::ToggleRemoteSearch(key))),
        );

    let mut panel = div()
        .w_full()
        .flex_shrink_0()
        .px(px(if compact { 8.0 } else { 12.0 }))
        .py(px(6.0))
        .bg(theme.elevated)
        .border_b_1()
        .border_color(theme.divider_hairline)
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(controls);

    if rs.searching {
        panel = panel.child(
            div()
                .text_size(px(11.0))
                .text_color(theme.accent)
                .child(view.t("sftp.rsearch.scanning").into_owned()),
        );
    } else if let Some(ref err) = rs.error {
        panel = panel.child(
            Banner::new(format!("sftp-{slug}-rsearch-err"), err.clone(), ct)
                .tone(Tone::Danger)
                .icon(IconName::ShieldAlert)
                .motion(motion),
        );
    } else if let Some(ref report) = rs.report {
        let mut stats_row = div().flex().items_center().gap(px(6.0)).child(
            div()
                .text_size(px(10.5))
                .text_color(theme.text_muted)
                .child(view.t_args(
                    "sftp.rsearch.stats",
                    &[
                        ("matches", &report.matches.len().to_string()),
                        ("dirs", &report.dirs_visited.to_string()),
                        ("files", &report.files_scanned.to_string()),
                    ],
                )),
        );
        if report.truncated {
            stats_row = stats_row.child(
                Badge::new(view.t("sftp.rsearch.truncated").into_owned(), ct)
                    .tone(Tone::Warning)
                    .size(ControlSize::Xs),
            );
        }
        if report.cancelled {
            stats_row = stats_row.child(
                Badge::new(view.t("sftp.rsearch.cancelled").into_owned(), ct)
                    .tone(Tone::Neutral)
                    .size(ControlSize::Xs),
            );
        }
        panel = panel.child(stats_row);

        if report.matches.is_empty() {
            panel = panel.child(
                div()
                    .text_size(px(11.0))
                    .text_color(theme.text_muted)
                    .child(view.t("sftp.rsearch.empty").into_owned()),
            );
        } else {
            let mut results = div()
                .id(SharedString::from(format!("sftp-{slug}-rsearch-results")))
                .w_full()
                .max_h(px(150.0))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap(px(3.0))
                .smooth_scroll();

            for (idx, m) in report.matches.iter().take(80).enumerate() {
                let is_dir = m.metadata.is_dir();
                let icon = if is_dir {
                    IconName::Folder
                } else {
                    IconName::Type
                };
                let entry_for_preview = SftpDirEntry {
                    name: m.name.clone(),
                    path: m.path.clone(),
                    longname: String::new(),
                    metadata: m.metadata.clone(),
                };
                let mut item_box = div()
                    .id(SharedString::from(format!("sftp-{slug}-rsm-{idx}")))
                    .w_full()
                    .px(px(6.0))
                    .py(px(4.0))
                    .rounded(px(5.0))
                    .bg(theme.control_bg)
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .cursor_pointer()
                    .on_click({
                        let jump_fn = dispatch(
                            sink,
                            SftpUiMsg::JumpToSearchMatch {
                                key,
                                matched: m.clone(),
                            },
                        );
                        move |_, window, cx| jump_fn(window, cx)
                    })
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .items_center()
                                    .gap(px(5.0))
                                    .child(render_icon(icon, 12.0, theme.accent))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .font_family(platform_mono_font())
                                            .text_size(px(11.0))
                                            .text_color(theme.text)
                                            .truncate()
                                            .child(SharedString::from(m.path.clone())),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .gap(px(4.0))
                                    .children((!is_dir).then(|| {
                                        IconButton::new(
                                            format!("sftp-{slug}-rsm-prev-{idx}"),
                                            IconName::Eye,
                                            ct,
                                        )
                                        .box_size(18.0)
                                        .icon_size(11.0)
                                        .tooltip(view.t("sftp.tooltip.preview").into_owned())
                                        .motion(motion)
                                        .on_click(
                                            dispatch(
                                                sink,
                                                SftpUiMsg::PreviewRemoteFile {
                                                    key,
                                                    entry: entry_for_preview,
                                                },
                                            ),
                                        )
                                    })),
                            ),
                    );

                if let Some(first_line) = m.line_matches.first() {
                    let snippet = format!(
                        "L{}: {}",
                        first_line.line_number,
                        first_line.line_text.trim()
                    );
                    item_box = item_box.child(
                        div()
                            .pl(px(17.0))
                            .font_family(platform_mono_font())
                            .text_size(px(10.0))
                            .text_color(theme.text_muted)
                            .truncate()
                            .child(SharedString::from(snippet)),
                    );
                }

                results = results.child(item_box);
            }
            panel = panel.child(results);
        }
    }

    Some(panel.into_any_element())
}

/// Renders the Drawer drag-out dropzone allowing users to drag remote items straight into their
/// local download folder from the single-pane Bound Drawer.
pub fn render_drawer_drag_drop_zone(
    snap: &SftpInstanceSnapshot,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let slug = snap.key.id_slug();
    let target_dir = snap
        .drag_out
        .last_staged_dir
        .clone()
        .unwrap_or_else(|| snap.local_dir.clone());
    let dir_str = target_dir.display().to_string();
    let drop_tint = theme.accent_subtle_bg;
    let accent = theme.accent;
    let sink_drop = Rc::clone(sink);

    div()
        .id(SharedString::from(format!("sftp-{slug}-drawer-dropzone")))
        .w_full()
        .flex_shrink_0()
        .px(px(10.0))
        .py(px(6.0))
        .bg(theme.control_bg)
        .border_t_1()
        .border_color(theme.divider_hairline)
        .flex()
        .items_center()
        .justify_between()
        .gap(px(6.0))
        .can_drop(|value, _, _| value.is::<RemoteDragPayload>())
        .drag_over::<RemoteDragPayload>(move |style, _, _, _| {
            style.bg(drop_tint).border_1().border_color(accent)
        })
        .on_drop::<RemoteDragPayload>(move |payload, window, cx| {
            sink_drop(
                HostAction::plugin_message(
                    PLUGIN_ID,
                    SftpUiMsg::DropRemoteToLocalDir {
                        source_key: payload.source_key,
                        entries: payload.entries.clone(),
                        target_dir: target_dir.clone(),
                    },
                ),
                window,
                cx,
            );
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(render_icon(IconName::Download, ICON_SM, theme.text_muted))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(10.5))
                        .text_color(theme.text_muted)
                        .truncate()
                        .child(view.t_args("sftp.drag.hint", &[("dir", &dir_str)])),
                ),
        )
        .into_any_element()
}

/// Renders the bilingual Transfer Conflict Resolution Modal (`Overwrite`, `Overwrite if Newer`,
/// `Rename`, `Skip`, `Cancel`, and `Apply to all` checkbox).
pub fn render_conflict_modal(
    prompt: &ConflictPromptSnapshot,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();
    let cid = prompt.id;

    let subtitle = match prompt.direction {
        TransferDirection::Upload => view.t("sftp.conflict.subtitle_upload").into_owned(),
        TransferDirection::Download => view.t("sftp.conflict.subtitle_download").into_owned(),
    };

    let info_card = |header: String, size: u64, mtime: Option<u64>, path: String| {
        div()
            .flex_1()
            .min_w_0()
            .p(px(10.0))
            .rounded(px(ct.radius_sm))
            .bg(theme.control_bg)
            .border_1()
            .border_color(theme.divider_hairline)
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(
                div()
                    .text_size(px(11.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.accent)
                    .child(SharedString::from(header)),
            )
            .child(
                div()
                    .font_family(platform_mono_font())
                    .text_size(px(11.0))
                    .text_color(theme.text)
                    .child(SharedString::from(format_bytes(size))),
            )
            .child(
                div()
                    .font_family(platform_mono_font())
                    .text_size(px(10.5))
                    .text_color(theme.text_muted)
                    .child(SharedString::from(format_mtime(mtime))),
            )
            .child(
                div()
                    .font_family(platform_mono_font())
                    .text_size(px(10.0))
                    .text_color(theme.text_muted)
                    .truncate()
                    .child(SharedString::from(path)),
            )
    };

    let footer = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_end()
        .gap(px(6.0))
        .child(
            Button::new(
                format!("sftp-conflict-cancel-{}", cid.0),
                view.t("sftp.action.cancel").into_owned(),
                ct,
            )
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Sm)
            .motion(motion)
            .on_click(dispatch(sink, SftpUiMsg::CancelConflict(cid))),
        )
        .child(
            Button::new(
                format!("sftp-conflict-skip-{}", cid.0),
                view.t("sftp.conflict.skip").into_owned(),
                ct,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Sm)
            .motion(motion)
            .on_click(dispatch(
                sink,
                SftpUiMsg::ResolveConflict {
                    conflict_id: cid,
                    policy: TransferConflictPolicy::Skip,
                },
            )),
        )
        .child(
            Button::new(
                format!("sftp-conflict-rename-{}", cid.0),
                view.t("sftp.conflict.rename").into_owned(),
                ct,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Sm)
            .motion(motion)
            .on_click(dispatch(
                sink,
                SftpUiMsg::ResolveConflict {
                    conflict_id: cid,
                    policy: TransferConflictPolicy::Rename,
                },
            )),
        )
        .child(
            Button::new(
                format!("sftp-conflict-newer-{}", cid.0),
                view.t("sftp.conflict.overwrite_newer").into_owned(),
                ct,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Sm)
            .motion(motion)
            .on_click(dispatch(
                sink,
                SftpUiMsg::ResolveConflict {
                    conflict_id: cid,
                    policy: TransferConflictPolicy::OverwriteIfNewer,
                },
            )),
        )
        .child(
            Button::new(
                format!("sftp-conflict-overwrite-{}", cid.0),
                view.t("sftp.conflict.overwrite").into_owned(),
                ct,
            )
            .variant(ButtonVariant::Primary)
            .size(ControlSize::Sm)
            .motion(motion)
            .on_click(dispatch(
                sink,
                SftpUiMsg::ResolveConflict {
                    conflict_id: cid,
                    policy: TransferConflictPolicy::Overwrite,
                },
            )),
        );

    let vw = f32::from(view.viewport_size.width);
    let vh = f32::from(view.viewport_size.height);
    let conflict_w = if vw.is_finite() && vw > 0.0 {
        (vw - 32.0).clamp(320.0, 500.0)
    } else {
        500.0
    };
    let conflict_max_h = if vh.is_finite() && vh > 0.0 {
        (vh - 48.0).max(240.0)
    } else {
        560.0
    };

    Modal::new(format!("sftp-conflict-modal-{}", cid.0), ct)
        .width(conflict_w)
        .max_height(conflict_max_h)
        .scrollable(true)
        .title(view.t("sftp.conflict.title").into_owned())
        .subtitle(subtitle)
        .icon(IconName::ShieldAlert)
        .close_icon(IconName::Close)
        .motion(motion)
        .on_dismiss(dispatch(sink, SftpUiMsg::CancelConflict(cid)))
        .footer(footer)
        .child(
            div()
                .text_size(px(12.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text)
                .truncate()
                .child(SharedString::from(prompt.file_name.clone())),
        )
        .child(
            div()
                .w_full()
                .flex()
                .items_stretch()
                .gap(px(10.0))
                .child(info_card(
                    view.t("sftp.conflict.source").into_owned(),
                    prompt.source_info.size,
                    prompt.source_info.mtime,
                    prompt.source_path.clone(),
                ))
                .child(info_card(
                    view.t("sftp.conflict.existing").into_owned(),
                    prompt.existing_info.size,
                    prompt.existing_info.mtime,
                    prompt.target_path.clone(),
                )),
        )
        .child(
            Checkbox::new(
                format!("sftp-conflict-apply-all-{}", cid.0),
                prompt.apply_to_all,
                IconName::Check,
                ct,
            )
            .label(view.t("sftp.conflict.apply_all").into_owned())
            .motion(motion)
            .on_toggle(dispatch(sink, SftpUiMsg::ToggleConflictApplyToAll(cid))),
        )
        .into_any_element()
}

/// Renders the lightweight built-in text/code/log/image Preview & Quick-Edit Modal overlay.
pub fn render_preview_modal(
    snap: &SftpInstanceSnapshot,
    preview: &RemotePreviewState,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();
    let key = snap.key;
    let slug = key.id_slug();
    let dirty = preview.is_dirty();

    let ext_entry = SftpDirEntry {
        name: preview.file_name.clone(),
        path: preview.remote_path.clone(),
        longname: String::new(),
        metadata: pawsh_ssh::SftpMetadata {
            kind: SftpFileKind::File,
            size: preview.size_bytes,
            permissions: preview.permissions,
            uid: None,
            gid: None,
            mtime: preview.mtime,
            atime: None,
        },
    };

    let mut meta_bar = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(px(6.0));

    let mut left_meta = div().flex().items_center().gap(px(6.0));
    match &preview.kind {
        PreviewContentKind::Text { language, .. } => {
            left_meta = left_meta.child(
                Badge::new(language.clone(), ct)
                    .tone(Tone::Accent)
                    .size(ControlSize::Xs),
            );
            if dirty {
                left_meta = left_meta.child(
                    Badge::new(view.t("sftp.preview.dirty").into_owned(), ct)
                        .tone(Tone::Warning)
                        .size(ControlSize::Xs),
                );
            } else {
                left_meta = left_meta.child(
                    Badge::new(view.t("sftp.preview.clean").into_owned(), ct)
                        .tone(Tone::Success)
                        .size(ControlSize::Xs),
                );
            }
        }
        PreviewContentKind::Image { format_label, .. } => {
            left_meta = left_meta.child(
                Badge::new(format_label.clone(), ct)
                    .tone(Tone::Accent)
                    .size(ControlSize::Xs),
            );
        }
        _ => {}
    }

    left_meta = left_meta.child(
        div()
            .font_family(platform_mono_font())
            .text_size(px(10.5))
            .text_color(theme.text_muted)
            .child(SharedString::from(format!(
                "{} · {}",
                format_bytes(preview.size_bytes),
                format_permissions_octal(preview.permissions)
            ))),
    );

    let mut right_meta = div().flex().items_center().gap(px(6.0));
    if let PreviewContentKind::Text { editing, .. } = &preview.kind {
        right_meta = right_meta.child(
            Chip::new(
                format!("sftp-{slug}-prev-mode"),
                if *editing {
                    view.t("sftp.preview.edit_mode").into_owned()
                } else {
                    view.t("sftp.preview.read_mode").into_owned()
                },
                ct,
            )
            .size(ControlSize::Xs)
            .icon(IconName::Edit)
            .active(*editing)
            .motion(motion)
            .on_click(dispatch(sink, SftpUiMsg::TogglePreviewEditMode(key))),
        );
    }
    right_meta = right_meta.child(
        Button::new(
            format!("sftp-{slug}-prev-ext"),
            view.t("sftp.action.edit_external").into_owned(),
            ct,
        )
        .variant(ButtonVariant::Secondary)
        .size(ControlSize::Xs)
        .motion(motion)
        .on_click(dispatch(
            sink,
            SftpUiMsg::EditRemoteExternal {
                key,
                entry: ext_entry.clone(),
            },
        )),
    );

    meta_bar = meta_bar.child(left_meta).child(right_meta);

    let content_el: AnyElement = match &preview.kind {
        PreviewContentKind::Loading => EmptyState::new(view.t("sftp.loading").into_owned(), ct)
            .icon(IconName::RefreshCw)
            .motion(motion)
            .into_any_element(),
        PreviewContentKind::Error(err) => {
            Banner::new(format!("sftp-{slug}-prev-err"), err.clone(), ct)
                .tone(Tone::Danger)
                .icon(IconName::ShieldAlert)
                .motion(motion)
                .into_any_element()
        }
        PreviewContentKind::Binary => div()
            .w_full()
            .p(px(12.0))
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(
                EmptyState::new(view.t("sftp.preview.binary_notice").into_owned(), ct)
                    .icon(IconName::Download)
                    .motion(motion),
            )
            .child(
                div().flex().justify_center().gap(px(8.0)).child(
                    Button::new(
                        format!("sftp-{slug}-prev-bin-dl"),
                        view.t("sftp.action.download").into_owned(),
                        ct,
                    )
                    .variant(ButtonVariant::Primary)
                    .size(ControlSize::Sm)
                    .motion(motion)
                    .on_click(dispatch(
                        sink,
                        SftpUiMsg::DownloadEntry {
                            key,
                            entry: ext_entry,
                        },
                    )),
                ),
            )
            .into_any_element(),
        PreviewContentKind::Image { local_path, .. } => div()
            .w_full()
            .min_h(px(220.0))
            .p(px(12.0))
            .rounded(px(ct.radius_sm))
            .bg(theme.control_bg)
            .border_1()
            .border_color(theme.divider_hairline)
            .flex()
            .items_center()
            .justify_center()
            .child(
                img(local_path.clone())
                    .max_w(px(560.0))
                    .max_h(px(340.0))
                    .object_fit(ObjectFit::Contain),
            )
            .into_any_element(),
        PreviewContentKind::Text {
            draft,
            editing,
            cursor,
            ..
        } => {
            let mut box_el = div().w_full().flex().flex_col().gap(px(6.0));
            if *editing {
                box_el = box_el.child(
                    div()
                        .text_size(px(10.5))
                        .text_color(theme.accent)
                        .child(view.t("sftp.preview.edit_hint").into_owned()),
                );
            }

            let display_text = if *editing {
                let pos = (*cursor).min(draft.len());
                let safe_pos = if draft.is_char_boundary(pos) {
                    pos
                } else {
                    draft.len()
                };
                let mut with_caret = String::with_capacity(draft.len() + 1);
                with_caret.push_str(&draft[..safe_pos]);
                with_caret.push('▏');
                with_caret.push_str(&draft[safe_pos..]);
                with_caret
            } else {
                draft.clone()
            };

            let mut lines_col = div()
                .id(SharedString::from(format!("sftp-{slug}-prev-code")))
                .w_full()
                .max_h(px(340.0))
                .overflow_y_scroll()
                .p(px(10.0))
                .rounded(px(ct.radius_sm))
                .bg(theme.control_bg)
                .border_1()
                .border_color(if *editing {
                    theme.accent
                } else {
                    theme.divider_hairline
                })
                .flex()
                .flex_col()
                .gap(px(1.0))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .smooth_scroll();

            for (idx, line) in display_text.split('\n').take(400).enumerate() {
                lines_col = lines_col.child(
                    div()
                        .w_full()
                        .flex()
                        .items_start()
                        .gap(px(10.0))
                        .child(
                            div()
                                .w(px(34.0))
                                .flex_shrink_0()
                                .text_right()
                                .font_family(platform_mono_font())
                                .text_size(px(11.0))
                                .text_color(theme.text_muted)
                                .child(SharedString::from((idx + 1).to_string())),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .font_family(platform_mono_font())
                                .text_size(px(11.5))
                                .text_color(theme.text)
                                .child(SharedString::from(if line.is_empty() {
                                    " ".to_string()
                                } else {
                                    line.to_string()
                                })),
                        ),
                );
            }

            box_el.child(lines_col).into_any_element()
        }
    };

    let mut footer = div()
        .w_full()
        .flex()
        .items_center()
        .justify_end()
        .gap(px(8.0));
    if dirty {
        footer = footer.child(
            Button::new(
                format!("sftp-{slug}-prev-revert"),
                view.t("sftp.preview.revert").into_owned(),
                ct,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Sm)
            .disabled(preview.saving)
            .motion(motion)
            .on_click(dispatch(sink, SftpUiMsg::RevertPreview(key))),
        );
    }
    footer = footer.child(
        Button::new(
            format!("sftp-{slug}-prev-close"),
            view.t("sftp.preview.close").into_owned(),
            ct,
        )
        .variant(ButtonVariant::Ghost)
        .size(ControlSize::Sm)
        .motion(motion)
        .on_click(dispatch(sink, SftpUiMsg::ClosePreview(key))),
    );
    if matches!(preview.kind, PreviewContentKind::Text { .. }) {
        footer = footer.child(
            Button::new(
                format!("sftp-{slug}-prev-save"),
                if preview.saving {
                    view.t("sftp.preview.saving").into_owned()
                } else {
                    view.t("sftp.preview.save").into_owned()
                },
                ct,
            )
            .variant(ButtonVariant::Primary)
            .size(ControlSize::Sm)
            .disabled(!dirty || preview.saving)
            .motion(motion)
            .on_click(dispatch(sink, SftpUiMsg::SavePreviewToRemote(key))),
        );
    }

    let vw = f32::from(view.viewport_size.width);
    let vh = f32::from(view.viewport_size.height);
    let preview_w = if vw.is_finite() && vw > 0.0 {
        (vw - 32.0).clamp(320.0, 640.0)
    } else {
        640.0
    };
    let preview_max_h = if vh.is_finite() && vh > 0.0 {
        (vh - 48.0).max(260.0)
    } else {
        580.0
    };

    let mut modal = Modal::new(format!("sftp-{slug}-preview-modal"), ct)
        .width(preview_w)
        .max_height(preview_max_h)
        .scrollable(true)
        .title(view.t_args("sftp.preview.title", &[("name", &preview.file_name)]))
        .subtitle(preview.remote_path.clone())
        .icon(IconName::Edit)
        .close_icon(IconName::Close)
        .motion(motion)
        .on_dismiss(dispatch(sink, SftpUiMsg::ClosePreview(key)))
        .footer(footer)
        .child(meta_bar);

    if let Some(ref err) = preview.save_error {
        modal = modal.child(
            Banner::new(format!("sftp-{slug}-prev-save-err"), err.clone(), ct)
                .tone(Tone::Danger)
                .icon(IconName::ShieldAlert)
                .motion(motion),
        );
    }

    modal.child(content_el).into_any_element()
}
