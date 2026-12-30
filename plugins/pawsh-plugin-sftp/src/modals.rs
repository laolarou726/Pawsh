//! SFTP overlays and accessory panels:
//! - Bilingual Transfer Conflict Modal (`Overwrite`, `Overwrite if Newer`, `Rename`, `Skip`, `Apply to all`)
//! - Built-in Lightweight Remote File Preview & Quick-Edit Modal (text/code/log/image)
//! - Recursive Remote Search panel (`pawsh_ssh::search_remote`)
//! - Per-host pinned directory Bookmarks bar
//! - Active External Remote Edit status strip (`pawsh_ssh::RemoteFileEditSession`)
//! - GPUI Drag-Out Download preview view & Drawer dropzone

use crate::PLUGIN_ID;
use crate::conflict::ConflictPromptSnapshot;
use crate::i18n::SftpKey;
use crate::icons::{icon_for_path, icon_for_remote_entry};
use crate::preview::{PreviewContentKind, RemotePreviewState};
use crate::selection::SftpPaneFocus;
use crate::state::{
    ActiveRemoteEditSnapshot, RemoteDragPayload, RemoteEditSyncStatus, SftpActiveInput,
    SftpInstanceKey, SftpInstanceSnapshot, SftpUiMsg,
};
use crate::transfers::{TransferDirection, format_mtime, format_permissions_octal};
use gpui_kit::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, ListSizingBehavior,
    MouseButton, ObjectFit, ParentElement, Render, SharedString, StatefulInteractiveElement,
    Styled, StyledImage, Window, canvas, div, img, point, px, size, transparent_black,
};
use pawsh_core::{CoreKey, format_bytes};
use pawsh_plugin_api::HostAction;
use pawsh_ssh::{SftpDirEntry, SftpFileKind, TransferConflictPolicy, detect_archive_format};
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, Checkbox, Chip, Divider, EmptyState, IconButton, Modal,
    Popover, VirtualList,
};
use pawsh_ui::motion::{PopoverEdge, SmoothScrollExt, lerp_hsla, with_hover_motion};
use pawsh_ui::ui_rem;
use pawsh_ui::{
    ChromeLayoutState, ControlSize, HostActionSink, ICON_SM, IconName, ResolvedTheme, Tone,
    WorkspaceRenderView, render_icon,
};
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

fn dispatch(
    sink: &HostActionSink,
    msg: SftpUiMsg,
) -> impl Fn(&mut Window, &mut gpui_kit::App) + 'static {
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
    bg: gpui_kit::Hsla,
    border: gpui_kit::Hsla,
    fg: gpui_kit::Hsla,
    accent: gpui_kit::Hsla,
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
            IconName::File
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
                    .text_size(ui_rem(11.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(self.fg)
                    .truncate()
                    .child(SharedString::from(self.label.clone())),
            )
            .child(
                div()
                    .font_family(platform_mono_font())
                    .text_size(ui_rem(10.0))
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
                    .icon(IconName::Bookmark)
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
                    .tooltip(view.msg(SftpKey::TooltipRenameBookmark))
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
                    .tooltip(view.msg(SftpKey::TooltipRemoveBookmark))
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
            .px(ui_rem(if compact { 8.0 } else { 12.0 }))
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
                    .text_size(ui_rem(10.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.text_muted)
                    .child(view.msg(SftpKey::BookmarksTitle)),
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
        .px(ui_rem(if compact { 8.0 } else { 12.0 }))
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

#[allow(
    clippy::too_many_arguments,
    reason = "remote-edit status row renderer takes edit snapshot, instance identifiers, view, sink, theme, component theme, and motion"
)]
fn render_single_edit_row(
    edit: &ActiveRemoteEditSnapshot,
    key: SftpInstanceKey,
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
            view.fmt(SftpKey::edit_watching(&edit.file_name)),
            false,
        ),
        RemoteEditSyncStatus::Uploading => (
            Tone::Warning,
            view.fmt(SftpKey::edit_uploading(&edit.file_name)),
            false,
        ),
        RemoteEditSyncStatus::Synced { .. } => (
            Tone::Success,
            view.fmt(SftpKey::edit_synced(&edit.file_name)),
            false,
        ),
        RemoteEditSyncStatus::Conflict { .. } => (
            Tone::Danger,
            view.fmt(SftpKey::edit_conflict(&edit.file_name)),
            true,
        ),
        RemoteEditSyncStatus::Error(err) => (
            Tone::Danger,
            SharedString::from(format!("{}: {err}", edit.file_name)),
            false,
        ),
    };

    let mut actions = div().flex_shrink_0().flex().items_center().gap(px(4.0));

    if is_conflict {
        actions = actions.child(
            Button::new(
                format!("sftp-{slug}-edit-force-{}", edit.id.0),
                view.msg(SftpKey::EditForceUpload),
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
                view.msg(SftpKey::EditSyncNow),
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
            view.msg(SftpKey::EditCloseSession),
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
                        .text_size(ui_rem(10.0))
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
        view.msg(SftpKey::RsearchFilenameBtn)
    } else {
        SharedString::from(rs.filename_query.clone())
    };
    let content_label = if rs.content_query.is_empty() {
        view.msg(SftpKey::RsearchContentBtn)
    } else {
        SharedString::from(rs.content_query.clone())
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
                .tooltip(view.msg(SftpKey::PlaceholderRemoteSearchName))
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
                .icon(IconName::FileText)
                .active(!rs.content_query.is_empty())
                .max_width(if compact { 120.0 } else { 180.0 })
                .tooltip(view.msg(SftpKey::PlaceholderRemoteSearchContent))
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
                view.msg(rs.mode.message_key()),
                ct,
            )
            .size(ControlSize::Xs)
            .motion(motion)
            .on_click(dispatch(sink, SftpUiMsg::CycleRemoteSearchMode(key))),
        )
        .child(
            Chip::new(
                format!("sftp-{slug}-rsearch-case"),
                view.msg(SftpKey::RsearchCaseSensitive),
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
                view.msg(SftpKey::RsearchHidden),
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
                view.msg(SftpKey::RsearchStop),
                ct,
            )
            .variant(ButtonVariant::DangerOutline)
            .size(ControlSize::Xs)
            .motion(motion)
            .on_click(dispatch(sink, SftpUiMsg::CancelRemoteSearch(key)))
        } else {
            Button::new(
                format!("sftp-{slug}-rsearch-run"),
                view.msg(SftpKey::RsearchRun),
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
                .size(ControlSize::Xs)
                .motion(motion)
                .on_click(dispatch(sink, SftpUiMsg::ToggleRemoteSearch(key))),
        );

    let mut panel = div()
        .w_full()
        .flex_shrink_0()
        .px(ui_rem(if compact { 8.0 } else { 12.0 }))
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
                .text_size(ui_rem(11.0))
                .text_color(theme.accent)
                .child(view.msg(SftpKey::RsearchScanning)),
        );
    } else if let Some(ref err) = rs.error {
        panel = panel.child(
            Banner::new(format!("sftp-{slug}-rsearch-err"), err.clone(), ct)
                .tone(Tone::Danger)
                .icon(IconName::AlertCircle)
                .motion(motion),
        );
    } else if let Some(ref report) = rs.report {
        let mut stats_row = div().flex().items_center().gap(px(6.0)).child(
            div()
                .text_size(ui_rem(10.5))
                .text_color(theme.text_muted)
                .child(view.fmt(SftpKey::rsearch_stats(
                    report.matches.len(),
                    report.dirs_visited,
                    report.files_scanned,
                ))),
        );
        if report.truncated {
            stats_row = stats_row.child(
                Badge::new(view.msg(SftpKey::RsearchTruncated), ct)
                    .tone(Tone::Warning)
                    .size(ControlSize::Xs),
            );
        }
        if report.cancelled {
            stats_row = stats_row.child(
                Badge::new(view.msg(SftpKey::RsearchCancelled), ct)
                    .tone(Tone::Neutral)
                    .size(ControlSize::Xs),
            );
        }
        panel = panel.child(stats_row);

        if report.matches.is_empty() {
            panel = panel.child(
                div()
                    .text_size(ui_rem(11.0))
                    .text_color(theme.text_muted)
                    .child(view.msg(SftpKey::RsearchEmpty)),
            );
        } else {
            let matches_rc: Rc<[pawsh_ssh::RemoteSearchMatch]> =
                Rc::from(report.matches.as_slice());
            let row_heights: Rc<[f32]> = matches_rc
                .iter()
                .map(|m| {
                    if m.line_matches.is_empty() {
                        26.0
                    } else {
                        42.0
                    }
                })
                .collect::<Vec<_>>()
                .into();
            let slug_rc: Rc<str> = Rc::from(slug.as_str());
            let theme_arc = Arc::clone(view.theme);
            let preview_tip = view.msg(SftpKey::TooltipPreview);
            let sink_rc = Rc::clone(sink);

            let results = VirtualList::variable_item(
                SharedString::from(format!("sftp-{slug}-rsearch-results")),
                row_heights,
                move |idx, _, _| {
                    let Some(m) = matches_rc.get(idx) else {
                        return div().into_any_element();
                    };
                    let theme = theme_arc.as_ref();
                    let ct = &theme.components;
                    let is_dir = m.metadata.is_dir();
                    let icon = icon_for_path(is_dir, &m.path);
                    let entry_for_preview = SftpDirEntry {
                        name: m.name.clone(),
                        path: m.path.clone(),
                        longname: String::new(),
                        metadata: m.metadata.clone(),
                    };
                    let mut item_box =
                        div()
                            .id(SharedString::from(format!("sftp-{slug_rc}-rsm-{idx}")))
                            .w_full()
                            .h_full()
                            .px(px(6.0))
                            .py(px(4.0))
                            .rounded(px(5.0))
                            .bg(theme.control_bg)
                            .flex()
                            .flex_col()
                            .justify_center()
                            .gap(px(2.0))
                            .cursor_pointer()
                            .on_click({
                                let jump_fn = dispatch(
                                    &sink_rc,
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
                                                    .text_size(ui_rem(11.0))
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
                                                    format!("sftp-{slug_rc}-rsm-prev-{idx}"),
                                                    IconName::Eye,
                                                    ct,
                                                )
                                                .box_size(18.0)
                                                .icon_size(11.0)
                                                .tooltip(preview_tip.clone())
                                                .motion(motion)
                                                .on_click(dispatch(
                                                    &sink_rc,
                                                    SftpUiMsg::PreviewRemoteFile {
                                                        key,
                                                        entry: entry_for_preview,
                                                    },
                                                ))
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
                                .text_size(ui_rem(10.0))
                                .text_color(theme.text_muted)
                                .truncate()
                                .child(SharedString::from(snippet)),
                        );
                    }

                    item_box.into_any_element()
                },
            )
            .row_gap(px(3.0))
            .sizing_behavior(ListSizingBehavior::Infer)
            .motion(motion)
            .w_full()
            .max_h(px(150.0));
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
                        .text_size(ui_rem(10.5))
                        .text_color(theme.text_muted)
                        .truncate()
                        .child(view.fmt(SftpKey::drag_hint(&dir_str))),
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
        TransferDirection::Upload => view.msg(SftpKey::ConflictSubtitleUpload),
        TransferDirection::Download => view.msg(SftpKey::ConflictSubtitleDownload),
    };

    let info_card = |header: SharedString, size: u64, mtime: Option<u64>, path: String| {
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
                    .text_size(ui_rem(11.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.accent)
                    .child(header),
            )
            .child(
                div()
                    .font_family(platform_mono_font())
                    .text_size(ui_rem(11.0))
                    .text_color(theme.text)
                    .child(SharedString::from(format_bytes(size))),
            )
            .child(
                div()
                    .font_family(platform_mono_font())
                    .text_size(ui_rem(10.5))
                    .text_color(theme.text_muted)
                    .child(SharedString::from(format_mtime(mtime))),
            )
            .child(
                div()
                    .font_family(platform_mono_font())
                    .text_size(ui_rem(10.0))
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
                view.msg(CoreKey::CommonCancel),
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
                view.msg(SftpKey::ConflictSkip),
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
                view.msg(SftpKey::ConflictRename),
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
                view.msg(SftpKey::ConflictOverwriteNewer),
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
                view.msg(SftpKey::ConflictOverwrite),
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

    let conflict_w = 520.0_f32;
    let conflict_max_h = 600.0_f32;

    Modal::new(format!("sftp-conflict-modal-{}", cid.0), ct)
        .width(conflict_w)
        .max_height(conflict_max_h)
        .scrollable(true)
        .title(view.msg(SftpKey::ConflictTitle))
        .subtitle(subtitle)
        .icon(IconName::AlertTriangle)
        .close_icon(IconName::Close)
        .motion(motion)
        .on_dismiss(dispatch(sink, SftpUiMsg::CancelConflict(cid)))
        .footer(footer)
        .child(
            div()
                .text_size(ui_rem(12.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text)
                .truncate()
                .child(SharedString::from(prompt.file_name.clone())),
        )
        .child(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_stretch()
                .gap(ui_rem(10.0))
                .child(div().flex_1().min_w(ui_rem(200.0)).child(info_card(
                    view.msg(SftpKey::ConflictSource),
                    prompt.source_info.size,
                    prompt.source_info.mtime,
                    prompt.source_path.clone(),
                )))
                .child(div().flex_1().min_w(ui_rem(200.0)).child(info_card(
                    view.msg(SftpKey::ConflictExisting),
                    prompt.existing_info.size,
                    prompt.existing_info.mtime,
                    prompt.target_path.clone(),
                ))),
        )
        .child(
            Checkbox::new(
                format!("sftp-conflict-apply-all-{}", cid.0),
                prompt.apply_to_all,
                IconName::Check,
                ct,
            )
            .label(view.msg(SftpKey::ConflictApplyAll))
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
                    Badge::new(view.msg(SftpKey::PreviewDirty), ct)
                        .tone(Tone::Warning)
                        .size(ControlSize::Xs),
                );
            } else {
                left_meta = left_meta.child(
                    Badge::new(view.msg(SftpKey::PreviewClean), ct)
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
            .text_size(ui_rem(10.5))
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
                    view.msg(SftpKey::PreviewEditMode)
                } else {
                    view.msg(SftpKey::PreviewReadMode)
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
            view.msg(SftpKey::ActionEditExternal),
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
        PreviewContentKind::Loading => EmptyState::new(view.msg(SftpKey::Loading), ct)
            .icon(IconName::RefreshCw)
            .motion(motion)
            .into_any_element(),
        PreviewContentKind::Error(err) => {
            Banner::new(format!("sftp-{slug}-prev-err"), err.clone(), ct)
                .tone(Tone::Danger)
                .icon(IconName::AlertCircle)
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
                EmptyState::new(view.msg(SftpKey::PreviewBinaryNotice), ct)
                    .icon(IconName::FileCode)
                    .motion(motion),
            )
            .child(
                div().flex().justify_center().gap(px(8.0)).child(
                    Button::new(
                        format!("sftp-{slug}-prev-bin-dl"),
                        view.msg(SftpKey::ActionDownload),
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
                    .max_w_full()
                    .max_h(ui_rem(340.0))
                    .object_fit(ObjectFit::Contain),
            )
            .into_any_element(),
        PreviewContentKind::Text {
            draft,
            editing,
            cursor,
            ..
        } => {
            let mut box_el = div().relative().w_full().flex().flex_col().gap(px(6.0));
            let preview_ime_active = *editing
                && !view.settings_open
                && view.active_overlay.is_none()
                && view.active_popover.is_none();

            let (display_text, ime_cursor) = if *editing {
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
                (with_caret, Some(safe_pos))
            } else {
                (draft.clone(), None)
            };

            let lines_rc: Rc<[SharedString]> = display_text
                .split('\n')
                .map(|line| {
                    if line.is_empty() {
                        SharedString::new_static(" ")
                    } else {
                        SharedString::from(line.to_string())
                    }
                })
                .collect::<Vec<_>>()
                .into();
            let line_count = lines_rc.len();
            let text_muted = theme.text_muted;
            let text_fg = theme.text;
            let mono = platform_mono_font();

            let lines_col = VirtualList::uniform_item(
                SharedString::from(format!("sftp-{slug}-prev-code")),
                line_count,
                ui_rem(16.0),
                move |idx, _, _| {
                    let line = lines_rc
                        .get(idx)
                        .cloned()
                        .unwrap_or_else(|| SharedString::new_static(" "));
                    div()
                        .w_full()
                        .h_full()
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .child(
                            div()
                                .w(ui_rem(38.0))
                                .flex_shrink_0()
                                .text_right()
                                .font_family(mono)
                                .text_size(ui_rem(11.0))
                                .text_color(text_muted)
                                .child(SharedString::from((idx + 1).to_string())),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .font_family(mono)
                                .text_size(ui_rem(11.5))
                                .text_color(text_fg)
                                .whitespace_nowrap()
                                .truncate()
                                .child(line),
                        )
                        .into_any_element()
                },
            )
            .row_gap(px(1.0))
            .sizing_behavior(ListSizingBehavior::Infer)
            .motion(motion)
            .w_full()
            .max_h(ui_rem(340.0))
            .p(px(10.0))
            .rounded(px(ct.radius_sm))
            .bg(theme.control_bg)
            .border_1()
            .border_color(if *editing {
                theme.accent
            } else {
                theme.divider_hairline
            })
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());

            box_el = box_el.child(lines_col);
            if preview_ime_active && let Some(safe_pos) = ime_cursor {
                let scale = view.scale().factor();
                let gutter_w_px = 38.0 * scale + 10.0;
                let line_h_px = 16.0 * scale + 1.0;
                let char_w_px = (11.5 * scale * 0.6).max(6.0);
                let draft_snapshot = draft.clone();
                box_el = box_el.child(
                    canvas(
                        move |bounds, window, cx| {
                            let code_w = (f32::from(bounds.size.width) - gutter_w_px).max(20.0);
                            let code_bounds = gpui_kit::Bounds::new(
                                point(
                                    px(f32::from(bounds.origin.x) + gutter_w_px),
                                    bounds.origin.y,
                                ),
                                size(px(code_w), bounds.size.height),
                            );
                            if let Some(rect) = pawsh_ui::compute_multiline_ime_caret_bounds(
                                code_bounds,
                                &draft_snapshot,
                                safe_pos,
                                10.0,
                                line_h_px,
                                char_w_px,
                            ) {
                                pawsh_ui::report_focused_text_input_ime_rect(
                                    rect,
                                    u64::MAX,
                                    window,
                                    cx,
                                );
                            }
                        },
                        |_, (), _, _| {},
                    )
                    .absolute()
                    .inset_0(),
                );
            }
            box_el.into_any_element()
        }
    };

    let mut footer = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_end()
        .gap(ui_rem(8.0));
    if dirty {
        footer = footer.child(
            Button::new(
                format!("sftp-{slug}-prev-revert"),
                view.msg(SftpKey::PreviewRevert),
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
            view.msg(CoreKey::CommonClose),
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
                    view.msg(SftpKey::PreviewSaving)
                } else {
                    view.msg(SftpKey::PreviewSave)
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

    let preview_w = 660.0_f32;
    let preview_max_h = 660.0_f32;

    let mut modal = Modal::new(format!("sftp-{slug}-preview-modal"), ct)
        .width(preview_w)
        .max_height(preview_max_h)
        .scrollable(true)
        .title(view.fmt(SftpKey::preview_title(&preview.file_name)))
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
                .icon(IconName::AlertCircle)
                .motion(motion),
        );
    }

    modal.child(content_el).into_any_element()
}

const DELETE_MODAL_PREVIEW_LIMIT: usize = 80;
const CONTEXT_MENU_WIDTH_DESIGN: f32 = 216.0;
const CONTEXT_MENU_EDGE_MARGIN: f32 = 8.0;

/// Renders the confirmation modal for single or batch remote deletion.
pub fn render_delete_confirm_modal(
    snap: &SftpInstanceSnapshot,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> Option<AnyElement> {
    if snap.pending_delete.is_empty() {
        return None;
    }
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();
    let key = snap.key;
    let slug = key.id_slug();
    let entries = &snap.pending_delete;
    let count = entries.len();
    let has_dirs = entries.iter().any(|e| e.metadata.is_dir());

    let (title, prompt_text, confirm_label) = if count == 1 {
        (
            view.msg(SftpKey::DeleteModalTitleSingle),
            view.fmt(SftpKey::delete_prompt(&entries[0].name)),
            view.msg(SftpKey::ActionConfirmDelete),
        )
    } else {
        (
            view.fmt(SftpKey::delete_modal_title_batch(count)),
            view.fmt(SftpKey::delete_batch_prompt(count)),
            view.fmt(SftpKey::action_delete_count(count)),
        )
    };

    let footer = div()
        .w_full()
        .flex()
        .items_center()
        .justify_end()
        .gap(ui_rem(8.0))
        .child(
            Button::new(
                format!("sftp-{slug}-del-cancel"),
                view.msg(CoreKey::CommonCancel),
                ct,
            )
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Sm)
            .motion(motion)
            .on_click(dispatch(sink, SftpUiMsg::CancelDelete(key))),
        )
        .child(
            Button::new(format!("sftp-{slug}-del-confirm"), confirm_label, ct)
                .variant(ButtonVariant::Danger)
                .size(ControlSize::Sm)
                .icon(IconName::Trash)
                .motion(motion)
                .on_click(dispatch(sink, SftpUiMsg::ConfirmDelete(key))),
        );

    let mut modal = Modal::new(format!("sftp-{slug}-delete-modal"), ct)
        .width(440.0)
        .max_height(500.0)
        .scrollable(true)
        .title(title)
        .icon(IconName::AlertTriangle)
        .close_icon(IconName::Close)
        .motion(motion)
        .on_dismiss(dispatch(sink, SftpUiMsg::CancelDelete(key)))
        .footer(footer)
        .child(
            div()
                .text_size(ui_rem(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text)
                .child(prompt_text),
        );

    if has_dirs {
        modal = modal.child(
            div()
                .text_size(ui_rem(11.5))
                .text_color(theme.text_muted)
                .child(view.msg(SftpKey::DeleteDirRecursiveNote)),
        );
    }

    if count > 1 {
        let shown = count.min(DELETE_MODAL_PREVIEW_LIMIT);
        let overflow = count.saturating_sub(shown);
        let mut list = div()
            .id(SharedString::from(format!("sftp-{slug}-del-preview-list")))
            .w_full()
            .max_h(ui_rem(200.0))
            .overflow_y_scroll()
            .p(px(6.0))
            .rounded(px(ct.radius_sm))
            .bg(theme.control_bg)
            .border_1()
            .border_color(theme.divider_hairline)
            .flex()
            .flex_col()
            .gap(px(2.0));

        for entry in entries.iter().take(shown) {
            let is_dir = entry.metadata.is_dir();
            let icon = icon_for_remote_entry(entry);
            let meta_label = if is_dir {
                "DIR".to_string()
            } else {
                format_bytes(entry.metadata.size)
            };
            list = list.child(
                div()
                    .w_full()
                    .px(px(6.0))
                    .py(px(3.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                render_icon(
                                    icon,
                                    12.5,
                                    if is_dir {
                                        theme.accent
                                    } else {
                                        theme.text_muted
                                    },
                                )
                                .flex_shrink_0(),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(ui_rem(11.5))
                                    .text_color(theme.text)
                                    .truncate()
                                    .child(SharedString::from(entry.name.clone())),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .font_family(platform_mono_font())
                            .text_size(ui_rem(10.0))
                            .text_color(theme.text_muted)
                            .child(SharedString::from(meta_label)),
                    ),
            );
        }

        if overflow > 0 {
            list = list.child(
                div()
                    .px(px(6.0))
                    .py(px(3.0))
                    .text_size(ui_rem(11.0))
                    .text_color(theme.text_muted)
                    .child(view.fmt(SftpKey::delete_more_items(overflow))),
            );
        }

        modal = modal.child(list.smooth_scroll());
    }

    Some(modal.into_any_element())
}

#[inline]
const fn context_menu_chrome_insets(chrome: ChromeLayoutState) -> (f32, f32) {
    if chrome.swap_bars {
        (chrome.status_bar_height(), chrome.titlebar_height())
    } else {
        (chrome.titlebar_height(), chrome.status_bar_height())
    }
}

fn dispatch_menu_action(
    sink: &HostActionSink,
    key: SftpInstanceKey,
    msg: SftpUiMsg,
) -> impl Fn(&mut Window, &mut gpui_kit::App) + 'static {
    let sink = Rc::clone(sink);
    move |window, cx| {
        sink(
            HostAction::plugin_message(PLUGIN_ID, SftpUiMsg::CloseContextMenu(key)),
            window,
            cx,
        );
        sink(
            HostAction::plugin_message(PLUGIN_ID, msg.clone()),
            window,
            cx,
        );
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "context menu row helper takes id, icon, label, danger/disabled flags, theme, motion, and click callback"
)]
fn context_menu_row(
    id: impl Into<SharedString>,
    icon: IconName,
    label: impl Into<SharedString>,
    danger: bool,
    disabled: bool,
    theme: &ResolvedTheme,
    motion: pawsh_ui::motion::MotionPolicy,
    on_click: impl Fn(&mut Window, &mut gpui_kit::App) + 'static,
) -> AnyElement {
    let id = id.into();
    let label = label.into();
    let rest_fg = if disabled {
        theme.components.disabled_text()
    } else if danger {
        theme.danger
    } else {
        theme.text
    };
    let rest_icon_fg = if disabled {
        theme.components.disabled_text()
    } else if danger {
        theme.danger
    } else {
        theme.text_muted
    };
    let hover_bg = if danger {
        theme.danger.alpha(0.14)
    } else {
        theme.control_hover_bg
    };
    let hover_icon_fg = if danger { theme.danger } else { theme.text };
    let radius = theme.components.radius_sm;
    let click_rc = Rc::new(on_click);

    with_hover_motion(id.clone(), !disabled, &motion, move |hover_t| {
        let mut row = div()
            .id(SharedString::from(format!("{id}-body")))
            .w_full()
            .px(ui_rem(8.0))
            .py(ui_rem(5.0))
            .rounded(ui_rem(radius))
            .bg(lerp_hsla(transparent_black(), hover_bg, hover_t))
            .flex()
            .items_center()
            .gap(ui_rem(8.0))
            .child(
                render_icon(icon, 13.0, lerp_hsla(rest_icon_fg, hover_icon_fg, hover_t))
                    .flex_shrink_0(),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(ui_rem(12.0))
                    .font_weight(if danger {
                        FontWeight::MEDIUM
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(rest_fg)
                    .truncate()
                    .child(label),
            );
        if !disabled {
            let cb = Rc::clone(&click_rc);
            row = row
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    cb(window, cx);
                });
        }
        row
    })
    .into_any_element()
}

/// Renders the viewport-clamped right-click context menu for Remote and Local SFTP file lists.
pub fn render_context_menu(
    snap: &SftpInstanceSnapshot,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> Option<AnyElement> {
    let menu = snap.context_menu?;
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();
    let key = snap.key;
    let slug = key.id_slug();
    let connected = snap.connection.is_connected();

    let mut items: Vec<AnyElement> = Vec::new();
    let est_height: f32;

    match menu.pane {
        SftpPaneFocus::Remote => {
            if !connected {
                return None;
            }
            let selected = snap.selected_remote_entries();
            let count = selected.len();
            let has_selectable = !snap.visible_selectable_remote_paths().is_empty();
            let can_download = !snap.local_showing_drives;

            if count == 0 {
                est_height = 112.0;
                items.push(context_menu_row(
                    format!("sftp-{slug}-ctx-mkdir"),
                    IconName::FolderPlus,
                    view.msg(SftpKey::ActionNewFolder),
                    false,
                    false,
                    theme,
                    motion,
                    dispatch_menu_action(
                        sink,
                        key,
                        SftpUiMsg::FocusInput {
                            key,
                            input: SftpActiveInput::NewFolder,
                            initial: String::new(),
                        },
                    ),
                ));
                items.push(context_menu_row(
                    format!("sftp-{slug}-ctx-refresh"),
                    IconName::RefreshCw,
                    view.msg(SftpKey::ActionRefresh),
                    false,
                    false,
                    theme,
                    motion,
                    dispatch_menu_action(sink, key, SftpUiMsg::RefreshRemote(key)),
                ));
                items.push(context_menu_row(
                    format!("sftp-{slug}-ctx-select-all"),
                    IconName::CheckSquare,
                    view.msg(SftpKey::ActionSelectAll),
                    false,
                    !has_selectable,
                    theme,
                    motion,
                    dispatch_menu_action(sink, key, SftpUiMsg::SelectAllRemote(key)),
                ));
            } else if count == 1 {
                let entry = selected[0].clone();
                let is_dir = entry.metadata.is_dir();
                let is_archive = !is_dir && detect_archive_format(&entry.name).is_some();
                est_height = if is_dir {
                    290.0
                } else if is_archive {
                    345.0
                } else {
                    320.0
                };

                if is_dir {
                    items.push(context_menu_row(
                        format!("sftp-{slug}-ctx-open"),
                        IconName::FolderOpen,
                        view.msg(SftpKey::TooltipOpenFolder),
                        false,
                        false,
                        theme,
                        motion,
                        dispatch_menu_action(
                            sink,
                            key,
                            SftpUiMsg::NavigateRemote {
                                key,
                                path: entry.path.clone(),
                            },
                        ),
                    ));
                } else {
                    items.push(context_menu_row(
                        format!("sftp-{slug}-ctx-preview"),
                        IconName::Eye,
                        view.msg(SftpKey::ActionPreview),
                        false,
                        false,
                        theme,
                        motion,
                        dispatch_menu_action(
                            sink,
                            key,
                            SftpUiMsg::PreviewRemoteFile {
                                key,
                                entry: entry.clone(),
                            },
                        ),
                    ));
                    items.push(context_menu_row(
                        format!("sftp-{slug}-ctx-edit"),
                        IconName::Edit,
                        view.msg(SftpKey::ActionEditExternal),
                        false,
                        false,
                        theme,
                        motion,
                        dispatch_menu_action(
                            sink,
                            key,
                            SftpUiMsg::EditRemoteExternal {
                                key,
                                entry: entry.clone(),
                            },
                        ),
                    ));
                }
                items.push(context_menu_row(
                    format!("sftp-{slug}-ctx-download"),
                    IconName::Download,
                    view.msg(SftpKey::TooltipDownload),
                    false,
                    !can_download,
                    theme,
                    motion,
                    dispatch_menu_action(
                        sink,
                        key,
                        SftpUiMsg::DownloadEntry {
                            key,
                            entry: entry.clone(),
                        },
                    ),
                ));
                items.push(Divider::horizontal(ct).into_any_element());
                items.push(context_menu_row(
                    format!("sftp-{slug}-ctx-rename"),
                    IconName::Edit,
                    view.msg(SftpKey::ActionRename),
                    false,
                    false,
                    theme,
                    motion,
                    dispatch_menu_action(
                        sink,
                        key,
                        SftpUiMsg::FocusInput {
                            key,
                            input: SftpActiveInput::Rename {
                                original_path: entry.path.clone(),
                                original_name: entry.name.clone(),
                            },
                            initial: entry.name.clone(),
                        },
                    ),
                ));
                items.push(context_menu_row(
                    format!("sftp-{slug}-ctx-chmod"),
                    IconName::Sliders,
                    view.msg(SftpKey::ActionChmod),
                    false,
                    false,
                    theme,
                    motion,
                    dispatch_menu_action(
                        sink,
                        key,
                        SftpUiMsg::FocusInput {
                            key,
                            input: SftpActiveInput::Chmod {
                                target_path: entry.path.clone(),
                                target_name: entry.name.clone(),
                            },
                            initial: format_permissions_octal(entry.metadata.permissions),
                        },
                    ),
                ));
                items.push(context_menu_row(
                    format!("sftp-{slug}-ctx-chown"),
                    IconName::Users,
                    view.msg(SftpKey::ActionChown),
                    false,
                    false,
                    theme,
                    motion,
                    dispatch_menu_action(
                        sink,
                        key,
                        SftpUiMsg::OpenChownDialog {
                            key,
                            entry: entry.clone(),
                        },
                    ),
                ));
                items.push(context_menu_row(
                    format!("sftp-{slug}-ctx-copy"),
                    IconName::Copy,
                    view.msg(SftpKey::ActionCopyRemote),
                    false,
                    false,
                    theme,
                    motion,
                    dispatch_menu_action(
                        sink,
                        key,
                        SftpUiMsg::OpenCopyDialog {
                            key,
                            entry: entry.clone(),
                        },
                    ),
                ));
                items.push(context_menu_row(
                    format!("sftp-{slug}-ctx-archive"),
                    IconName::Package,
                    view.msg(SftpKey::ActionCompress),
                    false,
                    false,
                    theme,
                    motion,
                    dispatch_menu_action(
                        sink,
                        key,
                        SftpUiMsg::OpenArchiveDialog {
                            key,
                            entry: entry.clone(),
                        },
                    ),
                ));
                if is_archive {
                    items.push(context_menu_row(
                        format!("sftp-{slug}-ctx-extract"),
                        IconName::FolderOpen,
                        view.msg(SftpKey::ActionExtract),
                        false,
                        false,
                        theme,
                        motion,
                        dispatch_menu_action(
                            sink,
                            key,
                            SftpUiMsg::OpenExtractDialog { key, entry },
                        ),
                    ));
                }
                items.push(Divider::horizontal(ct).into_any_element());
                items.push(context_menu_row(
                    format!("sftp-{slug}-ctx-delete"),
                    IconName::Trash,
                    view.msg(CoreKey::CommonDelete),
                    true,
                    false,
                    theme,
                    motion,
                    dispatch_menu_action(sink, key, SftpUiMsg::RequestDeleteSelected(key)),
                ));
            } else {
                est_height = 178.0;
                items.push(
                    div()
                        .px(ui_rem(8.0))
                        .py(ui_rem(3.0))
                        .text_size(ui_rem(10.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text_muted)
                        .child(view.fmt(SftpKey::selection_count(count)))
                        .into_any_element(),
                );
                items.push(context_menu_row(
                    format!("sftp-{slug}-ctx-dl-batch"),
                    IconName::Download,
                    view.fmt(SftpKey::action_download_count(count)),
                    false,
                    !can_download,
                    theme,
                    motion,
                    dispatch_menu_action(sink, key, SftpUiMsg::DownloadSelected(key)),
                ));
                items.push(context_menu_row(
                    format!("sftp-{slug}-ctx-select-all"),
                    IconName::CheckSquare,
                    view.msg(SftpKey::ActionSelectAll),
                    false,
                    !has_selectable,
                    theme,
                    motion,
                    dispatch_menu_action(sink, key, SftpUiMsg::SelectAllRemote(key)),
                ));
                items.push(context_menu_row(
                    format!("sftp-{slug}-ctx-clear-sel"),
                    IconName::Close,
                    view.msg(SftpKey::ActionClearSelection),
                    false,
                    false,
                    theme,
                    motion,
                    dispatch_menu_action(sink, key, SftpUiMsg::ClearRemoteSelection(key)),
                ));
                items.push(Divider::horizontal(ct).into_any_element());
                items.push(context_menu_row(
                    format!("sftp-{slug}-ctx-del-batch"),
                    IconName::Trash,
                    view.fmt(SftpKey::action_delete_count(count)),
                    true,
                    false,
                    theme,
                    motion,
                    dispatch_menu_action(sink, key, SftpUiMsg::RequestDeleteSelected(key)),
                ));
            }
        }
        SftpPaneFocus::Local => {
            let selected = snap.selected_local_entries();
            let count = selected.len();
            let has_selectable = !snap.visible_selectable_local_paths().is_empty();
            let can_upload = connected && !snap.local_showing_drives;

            if count == 0 {
                est_height = 84.0;
                items.push(context_menu_row(
                    format!("sftp-{slug}-lctx-refresh"),
                    IconName::RefreshCw,
                    view.msg(SftpKey::ActionRefresh),
                    false,
                    false,
                    theme,
                    motion,
                    dispatch_menu_action(sink, key, SftpUiMsg::RefreshLocal(key)),
                ));
                if !snap.local_showing_drives {
                    items.push(context_menu_row(
                        format!("sftp-{slug}-lctx-select-all"),
                        IconName::CheckSquare,
                        view.msg(SftpKey::ActionSelectAll),
                        false,
                        !has_selectable,
                        theme,
                        motion,
                        dispatch_menu_action(sink, key, SftpUiMsg::SelectAllLocal(key)),
                    ));
                }
            } else if count == 1 {
                let entry = selected[0];
                est_height = if entry.is_dir { 150.0 } else { 122.0 };
                if entry.is_dir {
                    items.push(context_menu_row(
                        format!("sftp-{slug}-lctx-open"),
                        IconName::FolderOpen,
                        view.msg(SftpKey::TooltipOpenFolder),
                        false,
                        false,
                        theme,
                        motion,
                        dispatch_menu_action(
                            sink,
                            key,
                            SftpUiMsg::NavigateLocal {
                                key,
                                path: entry.path.clone(),
                            },
                        ),
                    ));
                }
                items.push(context_menu_row(
                    format!("sftp-{slug}-lctx-upload"),
                    IconName::Upload,
                    view.msg(SftpKey::TooltipUpload),
                    false,
                    !can_upload,
                    theme,
                    motion,
                    dispatch_menu_action(sink, key, SftpUiMsg::UploadSelected(key)),
                ));
                items.push(Divider::horizontal(ct).into_any_element());
                items.push(context_menu_row(
                    format!("sftp-{slug}-lctx-select-all"),
                    IconName::CheckSquare,
                    view.msg(SftpKey::ActionSelectAll),
                    false,
                    !has_selectable,
                    theme,
                    motion,
                    dispatch_menu_action(sink, key, SftpUiMsg::SelectAllLocal(key)),
                ));
                items.push(context_menu_row(
                    format!("sftp-{slug}-lctx-clear"),
                    IconName::Close,
                    view.msg(SftpKey::ActionClearSelection),
                    false,
                    false,
                    theme,
                    motion,
                    dispatch_menu_action(sink, key, SftpUiMsg::ClearLocalSelection(key)),
                ));
            } else {
                est_height = 148.0;
                items.push(
                    div()
                        .px(ui_rem(8.0))
                        .py(ui_rem(3.0))
                        .text_size(ui_rem(10.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text_muted)
                        .child(view.fmt(SftpKey::selection_count(count)))
                        .into_any_element(),
                );
                items.push(context_menu_row(
                    format!("sftp-{slug}-lctx-upload-batch"),
                    IconName::Upload,
                    view.fmt(SftpKey::action_upload_count(count)),
                    false,
                    !can_upload,
                    theme,
                    motion,
                    dispatch_menu_action(sink, key, SftpUiMsg::UploadSelected(key)),
                ));
                items.push(context_menu_row(
                    format!("sftp-{slug}-lctx-select-all"),
                    IconName::CheckSquare,
                    view.msg(SftpKey::ActionSelectAll),
                    false,
                    !has_selectable,
                    theme,
                    motion,
                    dispatch_menu_action(sink, key, SftpUiMsg::SelectAllLocal(key)),
                ));
                items.push(context_menu_row(
                    format!("sftp-{slug}-lctx-clear"),
                    IconName::Close,
                    view.msg(SftpKey::ActionClearSelection),
                    false,
                    false,
                    theme,
                    motion,
                    dispatch_menu_action(sink, key, SftpUiMsg::ClearLocalSelection(key)),
                ));
            }
        }
    }

    let vp = view.viewport_metrics();
    let (top_inset, bottom_inset) = context_menu_chrome_insets(view.chrome_layout);
    let rect = vp.clamp_anchored_rect(
        point(px(menu.anchor_x), px(menu.anchor_y)),
        size(CONTEXT_MENU_WIDTH_DESIGN, est_height),
        top_inset,
        bottom_inset,
        CONTEXT_MENU_EDGE_MARGIN,
    );

    let pop = Popover::new(format!("sftp-{slug}-context-menu-popover"), ct)
        .edge(PopoverEdge::Top)
        .width(rect.width_design())
        .max_height(rect.max_height_design())
        .padding(5.0)
        .motion(motion)
        .child(
            div()
                .id(SharedString::from(format!("sftp-{slug}-ctx-scroll")))
                .w_full()
                .min_h(ui_rem(0.0))
                .max_h(rect.scroll_max_height)
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap(px(1.0))
                .children(items)
                .smooth_scroll(),
        );

    let close_left = dispatch(sink, SftpUiMsg::CloseContextMenu(key));
    let close_right = dispatch(sink, SftpUiMsg::CloseContextMenu(key));

    Some(
        div()
            .id(SharedString::from(format!("sftp-{slug}-ctx-backdrop")))
            .absolute()
            .inset_0()
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                cx.stop_propagation();
                close_left(window, cx);
            })
            .on_mouse_down(MouseButton::Right, move |_, window, cx| {
                cx.stop_propagation();
                close_right(window, cx);
            })
            .child(
                div()
                    .absolute()
                    .top(rect.top)
                    .left(rect.left)
                    .occlude()
                    .cursor_default()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .on_scroll(|_, _, cx| cx.stop_propagation())
                    .child(pop),
            )
            .into_any_element(),
    )
}
