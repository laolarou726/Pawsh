//! GPUI 0.3 views for `pawsh.sftp`:
//! - Full dual-pane file manager (`render_workspace_view`) for Workspace Tabs & Standalone OS Windows
//! - Streamlined right-docked browser (`render_right_drawer`) bound to the active SSH window/session

use crate::ACTIONS;
use crate::archive_ui::render_operation_dialog;
use crate::compare::render_compare_modal;
use crate::conflict::{ConflictPromptSnapshot, conflict_policy_key};
use crate::history::{TransferHistoryEntry, render_transfer_history_list};
use crate::i18n::SftpKey;
use crate::icons::{icon_for_local_entry, icon_for_remote_entry};
use crate::local_fs::{can_navigate_local_up, drive_chip_label, path_matches_drive};
use crate::marquee::{
    FILE_LIST_PAD_X_PX, FILE_LIST_PAD_Y_PX, FILE_LIST_ROW_GAP_PX, FILE_ROW_HEIGHT_DESIGN,
    MarqueeFileListElement,
};
use crate::modals::{
    RemoteDragPreviewView, render_active_edits_strip, render_bookmarks_bar, render_conflict_modal,
    render_context_menu, render_delete_confirm_modal, render_drawer_drag_drop_zone,
    render_preview_modal, render_remote_search_panel,
};
use crate::selection::{
    SelectionModifiers, SftpPaneFocus, compute_marquee_selection, is_selectable_local_entry,
    is_selectable_remote_entry,
};
use crate::state::{
    LocalEntry, RemoteDragPayload, SftpActiveInput, SftpConnectionState, SftpInstanceSnapshot,
    SftpUiMsg, SortColumn,
};
use crate::transfers::{
    TransferDirection, TransferItem, TransferStatus, compute_total_queue_progress, format_mtime,
    format_permissions_octal, format_permissions_rwx, remote_breadcrumbs,
};
use gpui_kit::{
    AnyElement, AppContext, ClickEvent, DispatchPhase, ElementId, FontWeight, InteractiveElement,
    IntoElement, ListSizingBehavior, MouseButton, MouseDownEvent, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, canvas, div, px, transparent_black,
};
use pawsh_core::{CoreKey, SessionId, format_bytes, format_duration_ms, format_rate};
use pawsh_ssh::{SftpDirEntry, SftpFileKind, SshProfile, detect_archive_format};
use pawsh_ui::components::{
    Badge, Banner, BreadcrumbBar, Button, ButtonVariant, Chip, DrawerContainer, DrawerDock,
    EmptyState, Icon, IconButton, ProgressBar, SectionHeader, StatusDot, TextInput, TooltipView,
    VirtualList,
};
use pawsh_ui::motion::{
    MotionChannel, MotionExt, MotionPolicy, MotionTokens, SmoothScrollExt, SpringPreset,
    TransitionPreset, lerp_hsla, with_hover_motion, with_hover_motion_cx, with_motion_value,
};
use pawsh_ui::ui_rem;
use pawsh_ui::{
    BASE_UI_REM_PX, ControlSize, DensityMetrics, HostActionSink, ICON_SM, IconName, ResolvedTheme,
    Tone, WhenExt, WorkspaceRenderView, browse_dir_input_row, browse_file_input_row,
    browse_file_or_dir_input_row, render_icon,
};
use std::cell::Cell;
use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

const COL_SIZE_WIDTH: f32 = 72.0;
const COL_PERMS_WIDTH: f32 = 86.0;
const COL_MODIFIED_WIDTH: f32 = 112.0;
const COL_ACTION_WIDTH: f32 = 20.0;

/// Prepaint IME layer barrier placed directly before SFTP modal surfaces so background SFTP/drawer
/// inputs cannot hijack IME positioning while a modal is active, while respecting higher-z
/// workbench covering modal barriers when portalled via `gpui_kit::deferred(...)`.
fn sftp_modal_ime_barrier() -> AnyElement {
    canvas(
        |_, window, cx| pawsh_ui::clear_window_ime_caret_in_frame(window, cx),
        |_, (), _, _| {},
    )
    .absolute()
    .w(px(0.0))
    .h(px(0.0))
    .into_any_element()
}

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
) -> impl Fn(&mut gpui_kit::Window, &mut gpui_kit::App) + 'static {
    let sink = Rc::clone(sink);
    move |window, cx| {
        sink(ACTIONS.message(msg.clone()), window, cx);
    }
}

/// Compact inline row action button that explicitly stops mouse/click propagation so clicking
/// a directory chevron or upload/download button never bubbles to the parent row's `on_click`.
fn row_action_button(
    id: impl Into<SharedString>,
    icon: IconName,
    tooltip: impl Into<SharedString>,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    on_click: impl Fn(&mut gpui_kit::Window, &mut gpui_kit::App) + 'static,
) -> AnyElement {
    let hover_bg = theme.control_hover_bg;
    let active_bg = theme.control_active_bg;
    let comp_copy = theme.components;
    let text_muted = theme.text_muted;
    let tip = tooltip.into();
    with_hover_motion(id.into(), true, &motion, move |hover_t| {
        div()
            .id("sftp-row-act-body")
            .w(ui_rem(20.0))
            .h(ui_rem(20.0))
            .rounded(ui_rem(5.0))
            .bg(lerp_hsla(transparent_black(), hover_bg, hover_t))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .flex_shrink_0()
            .active(move |s| s.bg(active_bg))
            .tooltip(TooltipView::for_text(tip, &comp_copy, motion))
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                on_click(window, cx);
            })
            .child(render_icon(icon, 12.0, text_muted))
    })
    .into_any_element()
}

/// Borrowed view model for the Transfer Queue & History footer panel.
pub struct TransferPanelView<'a> {
    pub transfers: &'a [TransferItem],
    pub history: &'a [TransferHistoryEntry],
    pub expanded: bool,
    pub show_history: bool,
}

/// Cached immutable SFTP snapshot + pre-filtered, pre-sorted visible directory indices
/// shared across scroll frames in O(1) via `Arc`.
#[derive(Clone, Debug)]
pub(crate) struct SftpCachedRenderSnap {
    pub(crate) snap: Arc<SftpInstanceSnapshot>,
    pub(crate) visible_local: Arc<[usize]>,
    pub(crate) visible_remote: Arc<[usize]>,
}

impl SftpCachedRenderSnap {
    pub(crate) fn from_arc(snap: Arc<SftpInstanceSnapshot>) -> Self {
        let visible_local: Arc<[usize]> = Arc::from(snap.visible_local_indices());
        let visible_remote: Arc<[usize]> = Arc::from(snap.visible_remote_indices());
        Self {
            snap,
            visible_local,
            visible_remote,
        }
    }
}

/// Renders the right-docked SFTP browser drawer bound to the active/locked SSH session,
/// wrapped in [`DrawerContainer`] (`DrawerDock::Right`) driven by [`pawsh_ui::motion::PresenceController`].
#[allow(
    clippy::too_many_arguments,
    reason = "SFTP drawer renderer receives instance snapshot, transfer panel view, sessions, profiles, conflict state, dimensions, view, and sink"
)]
pub fn render_drawer(
    snap: &SftpInstanceSnapshot,
    panel: &TransferPanelView<'_>,
    live_sessions: &[(SessionId, String)],
    saved_profiles: &[SshProfile],
    conflict_prompt: Option<&ConflictPromptSnapshot>,
    drawer_width_px: u32,
    progress: f32,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let cached = SftpCachedRenderSnap::from_arc(Arc::new(snap.clone()));
    render_drawer_cached(
        &cached,
        panel,
        live_sessions,
        saved_profiles,
        conflict_prompt,
        drawer_width_px,
        progress,
        view,
        sink,
    )
}

#[allow(
    clippy::too_many_arguments,
    reason = "cached SFTP drawer renderer threads cached snapshot, transfer panel, sessions, profiles, conflict prompt, dimensions, view, and sink"
)]
pub(crate) fn render_drawer_cached(
    cached: &SftpCachedRenderSnap,
    panel: &TransferPanelView<'_>,
    live_sessions: &[(SessionId, String)],
    saved_profiles: &[SshProfile],
    conflict_prompt: Option<&ConflictPromptSnapshot>,
    drawer_width_px: u32,
    progress: f32,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let snap = cached.snap.as_ref();
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();
    let key = snap.key;
    let slug = key.id_slug();

    let header = div()
        .w_full()
        .flex_shrink_0()
        .px(px(10.0))
        .py(px(8.0))
        .border_b_1()
        .border_color(theme.divider_hairline)
        .flex()
        .items_center()
        .justify_between()
        .gap(px(6.0))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(render_icon(IconName::FolderSync, 15.0, theme.accent).flex_shrink_0())
                .child(
                    div()
                        .min_w_0()
                        .text_size(ui_rem(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text)
                        .truncate()
                        .child(view.msg(SftpKey::DrawerTitle)),
                )
                .child(mode_pill(snap, view, theme)),
        )
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(2.0))
                .child(
                    IconButton::new(
                        format!("sftp-{slug}-follow"),
                        if snap.follow_active_ssh {
                            IconName::Link
                        } else {
                            IconName::Lock
                        },
                        ct,
                    )
                    .box_size(24.0)
                    .icon_size(ICON_SM)
                    .active(snap.follow_active_ssh)
                    .tooltip(view.msg(if snap.follow_active_ssh {
                        SftpKey::ActionFollowOn
                    } else {
                        SftpKey::ActionFollowOff
                    }))
                    .motion(motion)
                    .on_click(dispatch(sink, SftpUiMsg::ToggleFollowActiveSsh(key))),
                )
                .child(
                    IconButton::new(format!("sftp-{slug}-follow-cwd"), IconName::Terminal, ct)
                        .box_size(24.0)
                        .icon_size(ICON_SM)
                        .active(snap.follow_terminal_cwd)
                        .tooltip(view.msg(if snap.follow_terminal_cwd {
                            SftpKey::ActionFollowCwdOn
                        } else {
                            SftpKey::ActionFollowCwdOff
                        }))
                        .motion(motion)
                        .on_click(dispatch(sink, SftpUiMsg::ToggleFollowTerminalCwd(key))),
                )
                .child(
                    IconButton::new(format!("sftp-{slug}-to-tab"), IconName::AppWindow, ct)
                        .box_size(24.0)
                        .icon_size(ICON_SM)
                        .tooltip(view.msg(SftpKey::ActionOpenTab))
                        .motion(motion)
                        .on_click(dispatch(
                            sink,
                            SftpUiMsg::OpenBoundTab(snap.bound_session_id),
                        )),
                )
                .child(
                    IconButton::new(format!("sftp-{slug}-popout"), IconName::ExternalLink, ct)
                        .box_size(24.0)
                        .icon_size(ICON_SM)
                        .tooltip(view.msg(SftpKey::ActionPopoutWindow))
                        .motion(motion)
                        .on_click(dispatch(sink, SftpUiMsg::OpenStandaloneWindow)),
                )
                .child(
                    IconButton::new(format!("sftp-{slug}-close"), IconName::Close, ct)
                        .box_size(24.0)
                        .icon_size(ICON_SM)
                        .tooltip(view.msg(SftpKey::TooltipClose))
                        .motion(motion)
                        .on_click(dispatch(sink, SftpUiMsg::SetDrawerOpen(false))),
                ),
        );

    let metrics = view.viewport_metrics();
    let effective_drawer_w = if metrics.has_valid_width() {
        let design_vw = metrics.design_width();
        if design_vw > 480.0 {
            metrics
                .clamp_drawer_width_rems(drawer_width_px as f32, 0.45, 260.0)
                .0
                * BASE_UI_REM_PX
        } else {
            (drawer_width_px as f32).min((design_vw - 40.0).max(220.0))
        }
    } else {
        drawer_width_px as f32
    };

    let mut body = div()
        .relative()
        .size_full()
        .flex()
        .flex_col()
        .overflow_hidden()
        .child(header)
        .child(render_connection_strip(snap, true, view, sink));

    if let Some(banner) = render_status_banner(snap, view, sink) {
        body = body.child(banner);
    }
    if let Some(edits) = render_active_edits_strip(snap, true, view, sink) {
        body = body.child(edits);
    }
    if let Some(prompt) = render_active_input_bar(snap, view, sink) {
        body = body.child(prompt);
    }

    if snap.connection.is_connected() {
        body = body.child(render_remote_nav_bar(snap, true, view, sink));
        if let Some(bm_bar) = render_bookmarks_bar(snap, true, view, sink) {
            body = body.child(bm_bar);
        }
        if let Some(rsearch) = render_remote_search_panel(snap, true, view, sink) {
            body = body.child(rsearch);
        }
        body = body
            .child(render_drawer_actions_bar(snap, view, sink))
            .child(render_remote_file_list(cached, true, view, sink));
        if snap.drag_out.active_drag.is_some() {
            body = body.child(render_drawer_drag_drop_zone(snap, view, sink));
        }
    } else {
        body = body.child(render_disconnected_panel(
            snap,
            true,
            live_sessions,
            saved_profiles,
            view,
            sink,
        ));
    }

    body = body.child(render_transfer_queue(
        panel,
        key,
        snap.connection.is_connected(),
        true,
        view,
        sink,
    ));

    // Release drawer keyboard focus immediately when clicking outside the drawer (e.g. terminal pane).
    let has_drawer_overlay = snap.context_menu.is_some()
        || !snap.pending_delete.is_empty()
        || snap.preview.is_some()
        || snap.compare.is_some()
        || snap.operation_dialog.is_some()
        || conflict_prompt.is_some();
    let blur_sink = Rc::clone(sink);
    let drawer_focus_guard = canvas(
        |_, _, _| {},
        move |drawer_bounds, (), window, _cx| {
            let blur_sink = Rc::clone(&blur_sink);
            window.on_mouse_event(move |ev: &MouseDownEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture
                    && !has_drawer_overlay
                    && !drawer_bounds.contains(&ev.position)
                {
                    blur_sink(
                        ACTIONS.message(SftpUiMsg::ClearBrowserFocus(key)),
                        window,
                        cx,
                    );
                }
            });
        },
    )
    .absolute()
    .inset_0();
    body = body.child(drawer_focus_guard);

    let portal_modal = metrics.has_valid_width() && metrics.has_valid_height();
    let mut modal_overlays: Vec<AnyElement> = Vec::new();
    let mut menu_overlay: Option<AnyElement> = None;
    if let Some(el) = render_context_menu(snap, view, sink) {
        if portal_modal {
            menu_overlay = Some(el);
        } else {
            body = body.child(el);
        }
    }
    if let Some(el) = render_delete_confirm_modal(snap, view, sink) {
        if portal_modal {
            modal_overlays.push(el);
        } else {
            body = body.child(sftp_modal_ime_barrier()).child(el);
        }
    }
    if let Some(ref preview) = snap.preview {
        let el = render_preview_modal(snap, preview, view, sink);
        if portal_modal {
            modal_overlays.push(el);
        } else {
            body = body.child(sftp_modal_ime_barrier()).child(el);
        }
    }
    if let Some(ref compare) = snap.compare {
        let el = render_compare_modal(snap, compare, view, sink);
        if portal_modal {
            modal_overlays.push(el);
        } else {
            body = body.child(sftp_modal_ime_barrier()).child(el);
        }
    }
    if let Some(ref dialog) = snap.operation_dialog {
        let el = render_operation_dialog(key, dialog, view, sink);
        if portal_modal {
            modal_overlays.push(el);
        } else {
            body = body.child(sftp_modal_ime_barrier()).child(el);
        }
    }
    if let Some(prompt) = conflict_prompt {
        let el = render_conflict_modal(prompt, view, sink);
        if portal_modal {
            modal_overlays.push(el);
        } else {
            body = body.child(sftp_modal_ime_barrier()).child(el);
        }
    }

    let mut drawer_theme = *ct;
    drawer_theme.surface = theme.sidebar_bg;
    let drawer = DrawerContainer::new(
        DrawerDock::Right,
        effective_drawer_w,
        progress,
        &drawer_theme,
    )
    .motion(motion)
    .child(body)
    .into_any_element();

    if modal_overlays.is_empty() && menu_overlay.is_none() {
        drawer
    } else {
        let mut wrap = div().h_full().flex_shrink_0().child(drawer);
        for modal in modal_overlays {
            wrap = wrap.child(
                gpui_kit::deferred(
                    gpui_kit::anchored()
                        .position(gpui_kit::point(px(0.0), px(0.0)))
                        .child(
                            div()
                                .w(view.viewport_size.width)
                                .h(view.viewport_size.height)
                                .relative()
                                .child(sftp_modal_ime_barrier())
                                .child(modal),
                        ),
                )
                .with_priority(1),
            );
        }
        if let Some(menu) = menu_overlay {
            wrap = wrap.child(
                gpui_kit::deferred(
                    gpui_kit::anchored()
                        .position(gpui_kit::point(px(0.0), px(0.0)))
                        .child(
                            div()
                                .w(view.viewport_size.width)
                                .h(view.viewport_size.height)
                                .relative()
                                .child(menu),
                        ),
                )
                .with_priority(2),
            );
        }
        wrap.into_any_element()
    }
}

/// Renders the full dual-pane SFTP workspace view (used in Workspace Tabs & Standalone OS Windows).
pub fn render_workspace_view(
    snap: &SftpInstanceSnapshot,
    panel: &TransferPanelView<'_>,
    live_sessions: &[(SessionId, String)],
    saved_profiles: &[SshProfile],
    conflict_prompt: Option<&ConflictPromptSnapshot>,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let cached = SftpCachedRenderSnap::from_arc(Arc::new(snap.clone()));
    render_workspace_view_cached(
        &cached,
        panel,
        live_sessions,
        saved_profiles,
        conflict_prompt,
        view,
        sink,
    )
}

pub(crate) fn render_workspace_view_cached(
    cached: &SftpCachedRenderSnap,
    panel: &TransferPanelView<'_>,
    live_sessions: &[(SessionId, String)],
    saved_profiles: &[SshProfile],
    conflict_prompt: Option<&ConflictPromptSnapshot>,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let snap = cached.snap.as_ref();
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();
    let key = snap.key;
    let slug = key.id_slug();

    // Top bar: title, mode badge, connection controls, window/dock switcher.
    let dock_session = if key.is_standalone() {
        None
    } else {
        snap.bound_session_id
    };
    let editor_draft = snap.external_editor.clone().unwrap_or_default();
    let editor_label = if editor_draft.is_empty() {
        view.msg(SftpKey::ActionConfigureEditor)
    } else {
        SharedString::from(editor_draft.clone())
    };
    let top_right = div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_end()
        .gap(ui_rem(6.0))
        .children((!key.is_standalone()).then(|| {
            Chip::new(
                format!("sftp-{slug}-ws-follow-cwd"),
                view.msg(if snap.follow_terminal_cwd {
                    SftpKey::ActionFollowCwdOn
                } else {
                    SftpKey::ActionFollowCwdOff
                }),
                ct,
            )
            .size(ControlSize::Xs)
            .icon(IconName::Terminal)
            .active(snap.follow_terminal_cwd)
            .motion(motion)
            .on_click(dispatch(sink, SftpUiMsg::ToggleFollowTerminalCwd(key)))
        }))
        .child(
            Chip::new(
                format!("sftp-{slug}-conflict-policy"),
                view.msg(conflict_policy_key(snap.conflict_policy)),
                ct,
            )
            .size(ControlSize::Xs)
            .icon(IconName::Sliders)
            .tooltip(view.msg(SftpKey::TooltipConflictPolicy))
            .motion(motion)
            .on_click(dispatch(sink, SftpUiMsg::CycleConflictPolicy(key))),
        )
        .child(
            Chip::new(format!("sftp-{slug}-ext-editor-cfg"), editor_label, ct)
                .size(ControlSize::Xs)
                .icon(IconName::Edit)
                .active(!editor_draft.is_empty())
                .max_width(140.0)
                .tooltip(view.msg(SftpKey::PlaceholderExternalEditor))
                .motion(motion)
                .on_click(dispatch(
                    sink,
                    SftpUiMsg::FocusInput {
                        key,
                        input: SftpActiveInput::ExternalEditor,
                        initial: editor_draft,
                    },
                )),
        )
        .child(
            Button::new(
                format!("sftp-{slug}-dock-btn"),
                view.msg(SftpKey::ActionDockDrawer),
                ct,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Xs)
            .icon(IconName::PanelRight)
            .motion(motion)
            .on_click(dispatch(sink, SftpUiMsg::DockBoundSession(dock_session))),
        )
        .child(
            Button::new(
                format!("sftp-{slug}-popout-win"),
                view.msg(SftpKey::ActionPopoutWindow),
                ct,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Xs)
            .icon(IconName::ExternalLink)
            .motion(motion)
            .on_click(dispatch(sink, SftpUiMsg::OpenStandaloneWindow)),
        )
        .child(
            Chip::new(
                format!("sftp-{slug}-hidden"),
                view.msg(if snap.show_hidden {
                    SftpKey::ActionHiddenShow
                } else {
                    SftpKey::ActionHiddenHide
                }),
                ct,
            )
            .size(ControlSize::Xs)
            .active(snap.show_hidden)
            .motion(motion)
            .on_click(dispatch(sink, SftpUiMsg::ToggleShowHidden(key))),
        );

    let header = div()
        .w_full()
        .flex_shrink_0()
        .px(px(14.0))
        .py(px(10.0))
        .bg(theme.pane_header_bg)
        .border_b_1()
        .border_color(theme.divider_hairline)
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(px(10.0))
        .child(
            div()
                .flex_1()
                .min_w(px(160.0))
                .overflow_hidden()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(render_icon(IconName::FolderSync, 17.0, theme.accent).flex_shrink_0())
                .child(
                    div()
                        .min_w_0()
                        .text_size(ui_rem(14.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text)
                        .truncate()
                        .child(view.msg(SftpKey::Title)),
                )
                .child(mode_pill(snap, view, theme)),
        )
        .child(top_right);

    let mut root = div()
        .relative()
        .size_full()
        .bg(theme.window_bg)
        .flex()
        .flex_col()
        .overflow_hidden()
        .child(header)
        .child(render_connection_strip(snap, false, view, sink));

    if let Some(banner) = render_status_banner(snap, view, sink) {
        root = root.child(banner);
    }
    if let Some(edits) = render_active_edits_strip(snap, false, view, sink) {
        root = root.child(edits);
    }
    if let Some(prompt) = render_active_input_bar(snap, view, sink) {
        root = root.child(prompt);
    }

    // Action toolbar across Local <-> Remote panes
    root = root.child(render_dual_pane_toolbar(snap, view, sink));

    // Dual-pane split area (Local Files | Remote SFTP) — local pane accepts drag-out downloads!
    let local_drop_dir = snap.local_dir.clone();
    let accept_pane_drop = !snap.local_showing_drives;
    let drop_tint = theme.accent_subtle_bg;
    let accent = theme.accent;
    let sink_local_drop = Rc::clone(sink);
    let left_pane = div()
        .id(SharedString::from(format!("sftp-{slug}-local-drop-pane")))
        .flex_1()
        .min_w_0()
        .h_full()
        .flex()
        .flex_col()
        .overflow_hidden()
        .border_r_1()
        .border_color(theme.divider_hairline)
        .can_drop(move |value, _, _| accept_pane_drop && value.is::<RemoteDragPayload>())
        .drag_over::<RemoteDragPayload>(move |style, _, _, _| {
            style.bg(drop_tint).border_1().border_color(accent)
        })
        .on_drop::<RemoteDragPayload>(move |payload, window, cx| {
            if !accept_pane_drop {
                return;
            }
            sink_local_drop(
                ACTIONS.message(SftpUiMsg::DropRemoteToLocalDir {
                    source_key: payload.source_key,
                    entries: payload.entries.clone(),
                    target_dir: local_drop_dir.clone(),
                }),
                window,
                cx,
            );
        })
        .child(render_local_nav_bar(snap, view, sink))
        .children(render_local_drives_bar(snap, view, sink))
        .child(render_local_file_list(cached, view, sink));

    let mut right_pane = div()
        .flex_1()
        .min_w_0()
        .h_full()
        .flex()
        .flex_col()
        .overflow_hidden();

    if snap.connection.is_connected() {
        right_pane = right_pane.child(render_remote_nav_bar(snap, false, view, sink));
        if let Some(bm_bar) = render_bookmarks_bar(snap, false, view, sink) {
            right_pane = right_pane.child(bm_bar);
        }
        if let Some(rsearch) = render_remote_search_panel(snap, false, view, sink) {
            right_pane = right_pane.child(rsearch);
        }
        right_pane = right_pane.child(render_remote_file_list(cached, false, view, sink));
    } else {
        right_pane = right_pane.child(render_disconnected_panel(
            snap,
            false,
            live_sessions,
            saved_profiles,
            view,
            sink,
        ));
    }

    root = root
        .child(
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .flex()
                .flex_row()
                .items_stretch()
                .overflow_hidden()
                .child(left_pane)
                .child(right_pane),
        )
        .child(render_transfer_queue(
            panel,
            key,
            snap.connection.is_connected(),
            false,
            view,
            sink,
        ));

    // Release workspace browser focus when clicking outside the SFTP workspace view
    // (e.g. sidebars, drawers, or chrome inputs hosted by lower-priority UI plugins).
    let has_workspace_overlay = snap.context_menu.is_some()
        || !snap.pending_delete.is_empty()
        || snap.preview.is_some()
        || snap.compare.is_some()
        || snap.operation_dialog.is_some()
        || conflict_prompt.is_some();
    let blur_sink = Rc::clone(sink);
    let workspace_focus_guard = canvas(
        |_, _, _| {},
        move |root_bounds, (), window, _cx| {
            let blur_sink = Rc::clone(&blur_sink);
            window.on_mouse_event(move |ev: &MouseDownEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture
                    && !has_workspace_overlay
                    && !root_bounds.contains(&ev.position)
                {
                    blur_sink(
                        ACTIONS.message(SftpUiMsg::ClearBrowserFocus(key)),
                        window,
                        cx,
                    );
                }
            });
        },
    )
    .absolute()
    .inset_0();
    root = root.child(workspace_focus_guard);

    if let Some(el) = render_delete_confirm_modal(snap, view, sink) {
        root = root.child(sftp_modal_ime_barrier()).child(el);
    }
    if let Some(ref preview) = snap.preview {
        root = root
            .child(sftp_modal_ime_barrier())
            .child(render_preview_modal(snap, preview, view, sink));
    }
    if let Some(ref compare) = snap.compare {
        root = root
            .child(sftp_modal_ime_barrier())
            .child(render_compare_modal(snap, compare, view, sink));
    }
    if let Some(ref dialog) = snap.operation_dialog {
        root = root
            .child(sftp_modal_ime_barrier())
            .child(render_operation_dialog(key, dialog, view, sink));
    }
    if let Some(prompt) = conflict_prompt {
        root = root
            .child(sftp_modal_ime_barrier())
            .child(render_conflict_modal(prompt, view, sink));
    }

    let metrics = view.viewport_metrics();
    let portal_menu = metrics.has_valid_width() && metrics.has_valid_height();
    if let Some(menu) = render_context_menu(snap, view, sink) {
        if portal_menu {
            return div()
                .size_full()
                .child(root)
                .child(
                    gpui_kit::deferred(
                        gpui_kit::anchored()
                            .position(gpui_kit::point(px(0.0), px(0.0)))
                            .child(
                                div()
                                    .w(view.viewport_size.width)
                                    .h(view.viewport_size.height)
                                    .relative()
                                    .child(menu),
                            ),
                    )
                    .with_priority(2),
                )
                .into_any_element();
        }
        root = root.child(menu);
    }

    root.into_any_element()
}

fn mode_pill(
    snap: &SftpInstanceSnapshot,
    view: &WorkspaceRenderView<'_>,
    theme: &ResolvedTheme,
) -> AnyElement {
    let is_bound = matches!(
        snap.connection,
        SftpConnectionState::Connected {
            binding: pawsh_ssh::SftpBinding::BoundToSession(_),
            ..
        }
    ) || !snap.key.is_standalone();
    let label = view.msg(if is_bound {
        SftpKey::ModeBound
    } else {
        SftpKey::ModeStandalone
    });
    Badge::new(label, &theme.components)
        .tone(if is_bound {
            Tone::Accent
        } else {
            Tone::Neutral
        })
        .size(ControlSize::Xs)
        .into_any_element()
}

fn render_connection_strip(
    snap: &SftpInstanceSnapshot,
    compact: bool,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();
    let key = snap.key;
    let slug = key.id_slug();

    let (dot_color, pulsing, status_text) = match &snap.connection {
        SftpConnectionState::Disconnected => (
            theme.text_muted,
            false,
            view.msg(SftpKey::StatusDisconnected),
        ),
        SftpConnectionState::Connecting { label } => (
            theme.warning,
            true,
            view.fmt(SftpKey::status_connecting(label)),
        ),
        SftpConnectionState::Connected { label, .. } => (
            theme.success,
            false,
            view.fmt(SftpKey::status_connected(label)),
        ),
        SftpConnectionState::Reconnecting { .. } => {
            (theme.warning, true, view.msg(SftpKey::StatusReconnecting))
        }
        SftpConnectionState::Error(err) => {
            (theme.danger, false, view.fmt(SftpKey::status_error(err)))
        }
    };

    let mut row = div()
        .w_full()
        .flex_shrink_0()
        .px(ui_rem(if compact { 10.0 } else { 14.0 }))
        .py(px(6.0))
        .bg(theme.control_bg)
        .border_b_1()
        .border_color(theme.divider_hairline)
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .min_w_0()
                .flex_1()
                .child(
                    StatusDot::new(dot_color)
                        .size(7.0)
                        .pulsing(format!("sftp-{slug}-conn-pulse"), pulsing)
                        .motion(motion),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(ui_rem(11.5))
                        .text_color(theme.text)
                        .truncate()
                        .child(status_text),
                ),
        );

    let right = if snap.connection.is_connected() {
        div()
            .flex()
            .items_center()
            .gap(px(5.0))
            .flex_shrink_0()
            .child(
                IconButton::new(format!("sftp-{slug}-conn-refresh"), IconName::RefreshCw, ct)
                    .size(ControlSize::Xs)
                    .tooltip(view.msg(SftpKey::ActionRefresh))
                    .motion(motion)
                    .on_click(dispatch(sink, SftpUiMsg::RefreshRemote(key))),
            )
            .child(
                Button::new(
                    format!("sftp-{slug}-disconnect"),
                    view.msg(SftpKey::ActionDisconnect),
                    ct,
                )
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Xs)
                .motion(motion)
                .on_click(dispatch(sink, SftpUiMsg::Disconnect(key))),
            )
    } else {
        let qc_initial = snap.quick_connect_draft.clone();
        let qc_label = if qc_initial.is_empty() {
            view.msg(SftpKey::ActionConnect)
        } else {
            SharedString::from(qc_initial.clone())
        };
        let qc_tip = if qc_initial.is_empty() {
            view.msg(SftpKey::PlaceholderQuickConnect)
        } else {
            SharedString::from(qc_initial.clone())
        };
        div()
            .flex()
            .items_center()
            .gap(px(5.0))
            .flex_shrink_0()
            .child(
                Chip::new(format!("sftp-{slug}-qc-btn"), qc_label, ct)
                    .size(ControlSize::Xs)
                    .icon(IconName::Server)
                    .active(!qc_initial.is_empty())
                    .max_width(160.0)
                    .tooltip(qc_tip)
                    .motion(motion)
                    .on_click(dispatch(
                        sink,
                        SftpUiMsg::FocusInput {
                            key,
                            input: SftpActiveInput::QuickConnect,
                            initial: qc_initial,
                        },
                    )),
            )
    };

    row = row.child(right);
    row.into_any_element()
}

fn render_status_banner(
    snap: &SftpInstanceSnapshot,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> Option<AnyElement> {
    let (is_err, msg) = snap.status_banner.as_ref()?;
    let theme = view.theme.as_ref();
    let slug = snap.key.id_slug();
    let banner = Banner::new(
        format!("sftp-{slug}-status-banner"),
        msg.clone(),
        &theme.components,
    )
    .tone(if *is_err { Tone::Danger } else { Tone::Success })
    .icon(if *is_err {
        IconName::AlertCircle
    } else {
        IconName::Check
    })
    .dismiss(
        IconName::Close,
        dispatch(sink, SftpUiMsg::ClearBanner(snap.key)),
    )
    .motion(view.effective_motion());

    Some(
        div()
            .w_full()
            .flex_shrink_0()
            .px(px(8.0))
            .py(px(5.0))
            .border_b_1()
            .border_color(theme.divider_hairline)
            .child(banner)
            .into_any_element(),
    )
}

fn render_active_input_bar(
    snap: &SftpInstanceSnapshot,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> Option<AnyElement> {
    if !snap.active_input.is_active() {
        return None;
    }
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();
    let key = snap.key;
    let slug = key.id_slug();

    let (mode_label, placeholder) = match &snap.active_input {
        SftpActiveInput::QuickConnect => (
            view.msg(SftpKey::ActionConnect),
            view.msg(SftpKey::PlaceholderQuickConnect),
        ),
        SftpActiveInput::LocalPath => (
            view.msg(SftpKey::PaneLocal),
            view.msg(SftpKey::PlaceholderLocalPath),
        ),
        SftpActiveInput::RemotePath => (
            view.msg(SftpKey::PaneRemote),
            view.msg(SftpKey::PlaceholderRemotePath),
        ),
        SftpActiveInput::SearchFilter => (
            view.msg(SftpKey::TooltipSearch),
            view.msg(SftpKey::PlaceholderSearch),
        ),
        SftpActiveInput::NewFolder => (
            view.msg(SftpKey::ActionNewFolder),
            view.msg(SftpKey::PlaceholderNewFolder),
        ),
        SftpActiveInput::Rename { .. } => (
            view.msg(SftpKey::ActionRename),
            view.msg(SftpKey::PlaceholderRename),
        ),
        SftpActiveInput::Chmod { .. } => (
            view.msg(SftpKey::ActionChmod),
            view.msg(SftpKey::PlaceholderChmod),
        ),
        SftpActiveInput::UploadLocalPath => (
            view.msg(SftpKey::TooltipUpload),
            view.msg(SftpKey::PlaceholderUploadPath),
        ),
        SftpActiveInput::ExternalEditor => (
            view.msg(SftpKey::ActionConfigureEditor),
            view.msg(SftpKey::PlaceholderExternalEditor),
        ),
        SftpActiveInput::RemoteSearchFilename => (
            view.msg(SftpKey::RsearchFilenameBtn),
            view.msg(SftpKey::PlaceholderRemoteSearchName),
        ),
        SftpActiveInput::RemoteSearchContent => (
            view.msg(SftpKey::RsearchContentBtn),
            view.msg(SftpKey::PlaceholderRemoteSearchContent),
        ),
        SftpActiveInput::AddBookmark { .. } | SftpActiveInput::RenameBookmark { .. } => (
            view.msg(SftpKey::BookmarksTitle),
            view.msg(SftpKey::PlaceholderBookmarkLabel),
        ),
        SftpActiveInput::StageLocalFolder { .. } => (
            view.msg(SftpKey::ActionStageDownload),
            view.msg(SftpKey::PlaceholderStageFolder),
        ),
        SftpActiveInput::None => (SharedString::new_static(""), SharedString::new_static("")),
    };

    let sel_sink = Rc::clone(sink);
    let text_input =
        TextInput::from_state(format!("sftp-{slug}-active-input"), &snap.input_edit, ct)
            .placeholder(placeholder)
            .focused(
                !view.settings_open
                    && view.active_overlay.is_none()
                    && view.active_popover.is_none(),
            )
            .size(ControlSize::Sm)
            .motion(motion)
            .on_selection_change(move |anchor, cursor, window, cx| {
                sel_sink(
                    ACTIONS.message(SftpUiMsg::SetInputSelection {
                        key,
                        anchor,
                        cursor,
                    }),
                    window,
                    cx,
                );
            });

    let compact_browse = key.is_drawer();
    let (input_min_w, input_control): (f32, AnyElement) = match &snap.active_input {
        SftpActiveInput::LocalPath | SftpActiveInput::StageLocalFolder { .. } => {
            let browse_sink = Rc::clone(sink);
            let row = browse_dir_input_row(
                format!("sftp-{slug}-active-path"),
                text_input,
                None,
                view.i18n,
                ct,
                move |chosen, window, cx| {
                    browse_sink(
                        ACTIONS.message(SftpUiMsg::SetInputText { key, text: chosen }),
                        window,
                        cx,
                    );
                },
            )
            .size(ControlSize::Sm)
            .compact(compact_browse)
            .motion(motion);
            (
                if compact_browse { 140.0 } else { 180.0 },
                row.into_any_element(),
            )
        }
        SftpActiveInput::UploadLocalPath => {
            let browse_sink = Rc::clone(sink);
            let row = browse_file_or_dir_input_row(
                format!("sftp-{slug}-active-path"),
                text_input,
                None,
                None,
                view.i18n,
                ct,
                move |chosen, window, cx| {
                    browse_sink(
                        ACTIONS.message(SftpUiMsg::SetInputText { key, text: chosen }),
                        window,
                        cx,
                    );
                },
            )
            .size(ControlSize::Sm)
            .compact(compact_browse)
            .motion(motion);
            (
                if compact_browse { 160.0 } else { 220.0 },
                row.into_any_element(),
            )
        }
        SftpActiveInput::ExternalEditor => {
            let browse_sink = Rc::clone(sink);
            let row = browse_file_input_row(
                format!("sftp-{slug}-active-path"),
                text_input,
                None,
                view.i18n,
                ct,
                move |chosen, window, cx| {
                    browse_sink(
                        ACTIONS.message(SftpUiMsg::SetInputText { key, text: chosen }),
                        window,
                        cx,
                    );
                },
            )
            .size(ControlSize::Sm)
            .compact(compact_browse)
            .motion(motion);
            (
                if compact_browse { 140.0 } else { 180.0 },
                row.into_any_element(),
            )
        }
        _ => (120.0, text_input.into_any_element()),
    };

    Some(
        div()
            .w_full()
            .flex_shrink_0()
            .px(px(10.0))
            .py(px(6.0))
            .bg(theme.elevated)
            .border_b_1()
            .border_color(theme.accent)
            .flex()
            .flex_wrap()
            .items_center()
            .gap(ui_rem(6.0))
            .child(
                div().flex_shrink_0().child(
                    Badge::new(mode_label, ct)
                        .tone(Tone::Accent)
                        .size(ControlSize::Xs)
                        .max_width(110.0),
                ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(ui_rem(input_min_w))
                    .child(input_control),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(5.0))
                    .child(
                        Button::new(
                            format!("sftp-{slug}-input-apply"),
                            view.msg(SftpKey::ActionApply),
                            ct,
                        )
                        .variant(ButtonVariant::Primary)
                        .size(ControlSize::Sm)
                        .motion(motion)
                        .on_click(dispatch(sink, SftpUiMsg::SubmitInput(key))),
                    )
                    .child(
                        Button::new(
                            format!("sftp-{slug}-input-cancel"),
                            view.msg(CoreKey::CommonCancel),
                            ct,
                        )
                        .variant(ButtonVariant::Secondary)
                        .size(ControlSize::Sm)
                        .motion(motion)
                        .on_click(dispatch(sink, SftpUiMsg::CancelInput(key))),
                    ),
            )
            .motion_enter(
                format!("sftp-{slug}-input-bar-enter"),
                &motion,
                TransitionPreset::Fade,
            ),
    )
}

fn render_dual_pane_toolbar(
    snap: &SftpInstanceSnapshot,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();
    let key = snap.key;
    let slug = key.id_slug();
    let connected = snap.connection.is_connected();
    let selected_local_count = snap.selected_local_count();
    let selected_remotes: Vec<SftpDirEntry> = snap
        .selected_remote_entries()
        .into_iter()
        .cloned()
        .collect();
    let selected_remote_count = selected_remotes.len();

    let mut left = div()
        .flex_1()
        .min_w_0()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(5.0));

    let can_upload = connected && selected_local_count > 0 && !snap.local_showing_drives;
    let can_download = connected && selected_remote_count > 0 && !snap.local_showing_drives;
    let upload_label = if selected_local_count > 1 {
        view.fmt(SftpKey::action_upload_count(selected_local_count))
    } else {
        view.msg(SftpKey::ActionUpload)
    };
    let download_label = if selected_remote_count > 1 {
        view.fmt(SftpKey::action_download_count(selected_remote_count))
    } else {
        view.msg(SftpKey::ActionDownload)
    };

    left = left
        .child(
            Button::new(format!("sftp-{slug}-act-upload"), upload_label, ct)
                .variant(if can_upload {
                    ButtonVariant::Subtle
                } else {
                    ButtonVariant::Secondary
                })
                .size(ControlSize::Xs)
                .disabled(!can_upload)
                .motion(motion)
                .on_click(dispatch(sink, SftpUiMsg::UploadSelected(key))),
        )
        .child(
            Button::new(format!("sftp-{slug}-act-download"), download_label, ct)
                .variant(if can_download {
                    ButtonVariant::Subtle
                } else {
                    ButtonVariant::Secondary
                })
                .size(ControlSize::Xs)
                .disabled(!can_download)
                .motion(motion)
                .on_click(dispatch(sink, SftpUiMsg::DownloadSelected(key))),
        )
        .child(
            Button::new(
                format!("sftp-{slug}-act-mkdir"),
                view.msg(SftpKey::ActionNewFolder),
                ct,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Xs)
            .disabled(!connected)
            .motion(motion)
            .on_click(dispatch(
                sink,
                SftpUiMsg::FocusInput {
                    key,
                    input: SftpActiveInput::NewFolder,
                    initial: String::new(),
                },
            )),
        )
        .child(
            Button::new(
                format!("sftp-{slug}-act-compare"),
                view.msg(SftpKey::ActionCompareSync),
                ct,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Xs)
            .icon(IconName::FolderSync)
            .disabled(!connected || snap.local_showing_drives)
            .motion(motion)
            .on_click(dispatch(sink, SftpUiMsg::OpenFolderCompare(key))),
        )
        .child(
            Button::new(
                format!("sftp-{slug}-act-symlink"),
                view.msg(SftpKey::ActionCreateSymlink),
                ct,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Xs)
            .icon(IconName::FileSymlink)
            .disabled(!connected)
            .motion(motion)
            .on_click(dispatch(sink, SftpUiMsg::OpenSymlinkDialog(key))),
        );

    if selected_remote_count == 1 {
        let entry = selected_remotes[0].clone();
        let entry_path = entry.path.clone();
        let entry_name = entry.name.clone();
        let is_file = !entry.metadata.is_dir();
        let mode_str = format_permissions_octal(entry.metadata.permissions);
        if is_file {
            left = left
                .child(
                    Button::new(
                        format!("sftp-{slug}-act-preview"),
                        view.msg(SftpKey::ActionPreview),
                        ct,
                    )
                    .variant(ButtonVariant::Subtle)
                    .size(ControlSize::Xs)
                    .disabled(!connected)
                    .motion(motion)
                    .on_click(dispatch(
                        sink,
                        SftpUiMsg::PreviewRemoteFile {
                            key,
                            entry: entry.clone(),
                        },
                    )),
                )
                .child(
                    Button::new(
                        format!("sftp-{slug}-act-edit-ext"),
                        view.msg(SftpKey::ActionEditExternal),
                        ct,
                    )
                    .variant(ButtonVariant::Secondary)
                    .size(ControlSize::Xs)
                    .disabled(!connected)
                    .motion(motion)
                    .on_click(dispatch(
                        sink,
                        SftpUiMsg::EditRemoteExternal {
                            key,
                            entry: entry.clone(),
                        },
                    )),
                );
        }
        left = left
            .child(
                Button::new(
                    format!("sftp-{slug}-act-rename"),
                    view.msg(SftpKey::ActionRename),
                    ct,
                )
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Xs)
                .disabled(!connected)
                .motion(motion)
                .on_click(dispatch(
                    sink,
                    SftpUiMsg::FocusInput {
                        key,
                        input: SftpActiveInput::Rename {
                            original_path: entry_path.clone(),
                            original_name: entry_name.clone(),
                        },
                        initial: entry_name.clone(),
                    },
                )),
            )
            .child(
                Button::new(
                    format!("sftp-{slug}-act-chmod"),
                    view.msg(SftpKey::ActionChmod),
                    ct,
                )
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Xs)
                .disabled(!connected)
                .motion(motion)
                .on_click(dispatch(
                    sink,
                    SftpUiMsg::FocusInput {
                        key,
                        input: SftpActiveInput::Chmod {
                            target_path: entry_path,
                            target_name: entry_name,
                        },
                        initial: mode_str,
                    },
                )),
            )
            .child(
                Button::new(
                    format!("sftp-{slug}-act-chown"),
                    view.msg(SftpKey::ActionChown),
                    ct,
                )
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Xs)
                .disabled(!connected)
                .motion(motion)
                .on_click(dispatch(
                    sink,
                    SftpUiMsg::OpenChownDialog {
                        key,
                        entry: entry.clone(),
                    },
                )),
            )
            .child(
                Button::new(
                    format!("sftp-{slug}-act-copy"),
                    view.msg(SftpKey::ActionCopyRemote),
                    ct,
                )
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Xs)
                .disabled(!connected)
                .motion(motion)
                .on_click(dispatch(
                    sink,
                    SftpUiMsg::OpenCopyDialog {
                        key,
                        entry: entry.clone(),
                    },
                )),
            )
            .child(
                Button::new(
                    format!("sftp-{slug}-act-archive"),
                    view.msg(SftpKey::ActionCompress),
                    ct,
                )
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Xs)
                .disabled(!connected)
                .motion(motion)
                .on_click(dispatch(
                    sink,
                    SftpUiMsg::OpenArchiveDialog {
                        key,
                        entry: entry.clone(),
                    },
                )),
            )
            .children(
                (is_file && detect_archive_format(&entry.name).is_some()).then(|| {
                    Button::new(
                        format!("sftp-{slug}-act-extract"),
                        view.msg(SftpKey::ActionExtract),
                        ct,
                    )
                    .variant(ButtonVariant::Subtle)
                    .size(ControlSize::Xs)
                    .disabled(!connected)
                    .motion(motion)
                    .on_click(dispatch(
                        sink,
                        SftpUiMsg::OpenExtractDialog {
                            key,
                            entry: entry.clone(),
                        },
                    ))
                }),
            )
            .child(
                Button::new(
                    format!("sftp-{slug}-act-delete"),
                    view.msg(CoreKey::CommonDelete),
                    ct,
                )
                .variant(ButtonVariant::DangerOutline)
                .size(ControlSize::Xs)
                .icon(IconName::Trash)
                .disabled(!connected)
                .motion(motion)
                .on_click(dispatch(sink, SftpUiMsg::RequestDeleteSelected(key))),
            );
    } else if selected_remote_count > 1 {
        left = left
            .child(
                Badge::new(
                    view.fmt(SftpKey::selection_count(selected_remote_count)),
                    ct,
                )
                .tone(Tone::Accent)
                .size(ControlSize::Xs),
            )
            .child(
                Button::new(
                    format!("sftp-{slug}-act-delete"),
                    view.fmt(SftpKey::action_delete_count(selected_remote_count)),
                    ct,
                )
                .variant(ButtonVariant::DangerOutline)
                .size(ControlSize::Xs)
                .icon(IconName::Trash)
                .disabled(!connected)
                .motion(motion)
                .on_click(dispatch(sink, SftpUiMsg::RequestDeleteSelected(key))),
            );
    }

    let search_label = if snap.search_query.is_empty() {
        view.msg(SftpKey::PlaceholderSearch)
    } else {
        SharedString::from(snap.search_query.clone())
    };
    let current_search = snap.search_query.clone();
    let search_active = !current_search.is_empty();

    let search_tip = if current_search.is_empty() {
        view.msg(SftpKey::TooltipSearch)
    } else {
        SharedString::from(current_search.clone())
    };

    div()
        .w_full()
        .flex_shrink_0()
        .px(px(14.0))
        .py(px(6.0))
        .border_b_1()
        .border_color(theme.divider_hairline)
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(left)
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(
                    Chip::new(
                        format!("sftp-{slug}-rsearch-toggle"),
                        view.msg(SftpKey::ActionRemoteSearch),
                        ct,
                    )
                    .size(ControlSize::Xs)
                    .icon(IconName::FileSearch)
                    .active(snap.remote_search.open)
                    .disabled(!connected)
                    .tooltip(view.msg(SftpKey::TooltipRemoteSearch))
                    .motion(motion)
                    .on_click(dispatch(sink, SftpUiMsg::ToggleRemoteSearch(key))),
                )
                .child(
                    Chip::new(format!("sftp-{slug}-search"), search_label, ct)
                        .size(ControlSize::Xs)
                        .icon(IconName::Filter)
                        .active(search_active)
                        .max_width(180.0)
                        .tooltip(search_tip)
                        .motion(motion)
                        .on_click(dispatch(
                            sink,
                            SftpUiMsg::FocusInput {
                                key,
                                input: SftpActiveInput::SearchFilter,
                                initial: current_search,
                            },
                        )),
                ),
        )
        .into_any_element()
}

fn render_drawer_actions_bar(
    snap: &SftpInstanceSnapshot,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();
    let key = snap.key;
    let slug = key.id_slug();
    let selected_remotes: Vec<SftpDirEntry> = snap
        .selected_remote_entries()
        .into_iter()
        .cloned()
        .collect();
    let selected_count = selected_remotes.len();

    let mut row = div()
        .w_full()
        .flex_shrink_0()
        .px(px(8.0))
        .py(px(5.0))
        .border_b_1()
        .border_color(theme.divider_hairline)
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(4.0))
        .child(
            Button::new(
                format!("sftp-{slug}-drw-upload"),
                view.msg(SftpKey::ActionUploadPath),
                ct,
            )
            .variant(ButtonVariant::Subtle)
            .size(ControlSize::Xs)
            .motion(motion)
            .on_click(dispatch(
                sink,
                SftpUiMsg::FocusInput {
                    key,
                    input: SftpActiveInput::UploadLocalPath,
                    initial: snap.local_dir.display().to_string(),
                },
            )),
        )
        .child(
            Button::new(
                format!("sftp-{slug}-drw-mkdir"),
                view.msg(SftpKey::ActionNewFolder),
                ct,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Xs)
            .motion(motion)
            .on_click(dispatch(
                sink,
                SftpUiMsg::FocusInput {
                    key,
                    input: SftpActiveInput::NewFolder,
                    initial: String::new(),
                },
            )),
        )
        .child(
            Button::new(
                format!("sftp-{slug}-drw-compare"),
                view.msg(SftpKey::ActionCompareSync),
                ct,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Xs)
            .icon(IconName::FolderSync)
            .motion(motion)
            .on_click(dispatch(sink, SftpUiMsg::OpenFolderCompare(key))),
        )
        .child(
            Button::new(
                format!("sftp-{slug}-drw-symlink"),
                view.msg(SftpKey::ActionCreateSymlink),
                ct,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Xs)
            .motion(motion)
            .on_click(dispatch(sink, SftpUiMsg::OpenSymlinkDialog(key))),
        );

    if selected_count == 1 {
        let entry = selected_remotes[0].clone();
        let entry_path = entry.path.clone();
        let entry_name = entry.name.clone();
        let is_file = !entry.metadata.is_dir();
        let mode_str = format_permissions_octal(entry.metadata.permissions);
        if is_file {
            row = row
                .child(
                    Button::new(
                        format!("sftp-{slug}-drw-preview"),
                        view.msg(SftpKey::ActionPreview),
                        ct,
                    )
                    .variant(ButtonVariant::Subtle)
                    .size(ControlSize::Xs)
                    .motion(motion)
                    .on_click(dispatch(
                        sink,
                        SftpUiMsg::PreviewRemoteFile {
                            key,
                            entry: entry.clone(),
                        },
                    )),
                )
                .child(
                    Button::new(
                        format!("sftp-{slug}-drw-edit-ext"),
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
                            entry: entry.clone(),
                        },
                    )),
                );
        }
        row = row
            .child(
                Button::new(
                    format!("sftp-{slug}-drw-dl"),
                    view.msg(SftpKey::ActionDownload),
                    ct,
                )
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Xs)
                .motion(motion)
                .on_click(dispatch(
                    sink,
                    SftpUiMsg::DownloadEntry {
                        key,
                        entry: entry.clone(),
                    },
                )),
            )
            .child(
                Button::new(
                    format!("sftp-{slug}-drw-stage"),
                    view.msg(SftpKey::ActionStageDownload),
                    ct,
                )
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Xs)
                .motion(motion)
                .on_click(dispatch(
                    sink,
                    SftpUiMsg::FocusInput {
                        key,
                        input: SftpActiveInput::StageLocalFolder {
                            entry: entry.clone(),
                        },
                        initial: snap
                            .drag_out
                            .last_staged_dir
                            .as_ref()
                            .unwrap_or(&snap.local_dir)
                            .display()
                            .to_string(),
                    },
                )),
            )
            .child(
                Button::new(
                    format!("sftp-{slug}-drw-ren"),
                    view.msg(SftpKey::ActionRename),
                    ct,
                )
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Xs)
                .motion(motion)
                .on_click(dispatch(
                    sink,
                    SftpUiMsg::FocusInput {
                        key,
                        input: SftpActiveInput::Rename {
                            original_path: entry_path.clone(),
                            original_name: entry_name.clone(),
                        },
                        initial: entry_name.clone(),
                    },
                )),
            )
            .child(
                Button::new(
                    format!("sftp-{slug}-drw-chmod"),
                    view.msg(SftpKey::ActionChmod),
                    ct,
                )
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Xs)
                .motion(motion)
                .on_click(dispatch(
                    sink,
                    SftpUiMsg::FocusInput {
                        key,
                        input: SftpActiveInput::Chmod {
                            target_path: entry_path,
                            target_name: entry_name,
                        },
                        initial: mode_str,
                    },
                )),
            )
            .child(
                Button::new(
                    format!("sftp-{slug}-drw-chown"),
                    view.msg(SftpKey::ActionChown),
                    ct,
                )
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Xs)
                .motion(motion)
                .on_click(dispatch(
                    sink,
                    SftpUiMsg::OpenChownDialog {
                        key,
                        entry: entry.clone(),
                    },
                )),
            )
            .child(
                Button::new(
                    format!("sftp-{slug}-drw-copy"),
                    view.msg(SftpKey::ActionCopyRemote),
                    ct,
                )
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Xs)
                .motion(motion)
                .on_click(dispatch(
                    sink,
                    SftpUiMsg::OpenCopyDialog {
                        key,
                        entry: entry.clone(),
                    },
                )),
            )
            .child(
                Button::new(
                    format!("sftp-{slug}-drw-archive"),
                    view.msg(SftpKey::ActionCompress),
                    ct,
                )
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Xs)
                .motion(motion)
                .on_click(dispatch(
                    sink,
                    SftpUiMsg::OpenArchiveDialog {
                        key,
                        entry: entry.clone(),
                    },
                )),
            )
            .children(
                (is_file && detect_archive_format(&entry.name).is_some()).then(|| {
                    Button::new(
                        format!("sftp-{slug}-drw-extract"),
                        view.msg(SftpKey::ActionExtract),
                        ct,
                    )
                    .variant(ButtonVariant::Subtle)
                    .size(ControlSize::Xs)
                    .motion(motion)
                    .on_click(dispatch(
                        sink,
                        SftpUiMsg::OpenExtractDialog {
                            key,
                            entry: entry.clone(),
                        },
                    ))
                }),
            )
            .child(
                Button::new(
                    format!("sftp-{slug}-drw-del"),
                    view.msg(CoreKey::CommonDelete),
                    ct,
                )
                .variant(ButtonVariant::DangerOutline)
                .size(ControlSize::Xs)
                .icon(IconName::Trash)
                .motion(motion)
                .on_click(dispatch(sink, SftpUiMsg::RequestDeleteSelected(key))),
            );
    } else if selected_count > 1 {
        row = row
            .child(
                Badge::new(view.fmt(SftpKey::selection_count(selected_count)), ct)
                    .tone(Tone::Accent)
                    .size(ControlSize::Xs),
            )
            .child(
                Button::new(
                    format!("sftp-{slug}-drw-dl"),
                    view.fmt(SftpKey::action_download_count(selected_count)),
                    ct,
                )
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Xs)
                .motion(motion)
                .on_click(dispatch(sink, SftpUiMsg::DownloadSelected(key))),
            )
            .child(
                Button::new(
                    format!("sftp-{slug}-drw-del"),
                    view.fmt(SftpKey::action_delete_count(selected_count)),
                    ct,
                )
                .variant(ButtonVariant::DangerOutline)
                .size(ControlSize::Xs)
                .icon(IconName::Trash)
                .motion(motion)
                .on_click(dispatch(sink, SftpUiMsg::RequestDeleteSelected(key))),
            );
    }

    row.into_any_element()
}

fn render_local_nav_bar(
    snap: &SftpInstanceSnapshot,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();
    let key = snap.key;
    let slug = key.id_slug();
    let (dir_label, initial_path) = if snap.local_showing_drives {
        (view.msg(SftpKey::LocalDrivesRoot), String::new())
    } else {
        let dir_str = snap.local_dir.display().to_string();
        (SharedString::from(dir_str.clone()), dir_str)
    };
    let dir_tip = dir_label.clone();
    let hover_bg = theme.control_hover_bg;
    let active_bg = theme.control_active_bg;
    let can_up = can_navigate_local_up(&snap.local_dir, snap.local_showing_drives);
    let show_drives_btn = !snap.local_drives.is_empty() || snap.local_showing_drives;
    let on_path_click = dispatch(
        sink,
        SftpUiMsg::FocusInput {
            key,
            input: SftpActiveInput::LocalPath,
            initial: initial_path,
        },
    );

    div()
        .w_full()
        .h(px(36.0))
        .flex_shrink_0()
        .px(px(10.0))
        .bg(theme.pane_header_bg)
        .border_b_1()
        .border_color(theme.divider_hairline)
        .flex()
        .items_center()
        .justify_between()
        .gap(px(6.0))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .min_w_0()
                .flex_1()
                .overflow_hidden()
                .child(
                    div()
                        .text_size(ui_rem(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text_muted)
                        .whitespace_nowrap()
                        .flex_shrink_0()
                        .child(view.msg(SftpKey::PaneLocal)),
                )
                .child(with_hover_motion(
                    SharedString::from(format!("sftp-{slug}-local-path-hover")),
                    true,
                    &motion,
                    {
                        let local_path_id = SharedString::from(format!("sftp-{slug}-local-path"));
                        let rest_bg = theme.control_bg;
                        let rest_fg = theme.text_muted;
                        let hover_fg = theme.text;
                        let comp_copy = *ct;
                        move |hover_t| {
                            div()
                                .id(local_path_id)
                                .flex_1()
                                .min_w_0()
                                .h(px(24.0))
                                .overflow_hidden()
                                .px(px(8.0))
                                .rounded(px(6.0))
                                .bg(lerp_hsla(rest_bg, hover_bg, hover_t))
                                .flex()
                                .items_center()
                                .font_family(platform_mono_font())
                                .text_size(ui_rem(11.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(lerp_hsla(rest_fg, hover_fg, hover_t))
                                .cursor_pointer()
                                .active(move |s| s.bg(active_bg))
                                .tooltip(TooltipView::for_text(dir_tip, &comp_copy, motion))
                                .on_click(move |_, window, cx| on_path_click(window, cx))
                                .child(div().flex_1().min_w_0().truncate().child(dir_label))
                        }
                    },
                )),
        )
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(2.0))
                .child(
                    IconButton::new(format!("sftp-{slug}-local-up"), IconName::ArrowUp, ct)
                        .box_size(22.0)
                        .icon_size(ICON_SM)
                        .disabled(!can_up)
                        .tooltip(view.msg(SftpKey::ActionUp))
                        .motion(motion)
                        .on_click(dispatch(sink, SftpUiMsg::LocalUp(key))),
                )
                .children(show_drives_btn.then(|| {
                    IconButton::new(format!("sftp-{slug}-local-drives"), IconName::Monitor, ct)
                        .box_size(22.0)
                        .icon_size(ICON_SM)
                        .active(snap.local_showing_drives)
                        .tooltip(view.msg(SftpKey::TooltipLocalDrives))
                        .motion(motion)
                        .on_click(dispatch(sink, SftpUiMsg::LocalDrivesRoot(key)))
                }))
                .child(
                    IconButton::new(format!("sftp-{slug}-local-home"), IconName::Home, ct)
                        .box_size(22.0)
                        .icon_size(ICON_SM)
                        .tooltip(view.msg(SftpKey::ActionHome))
                        .motion(motion)
                        .on_click(dispatch(sink, SftpUiMsg::LocalHome(key))),
                )
                .child(
                    IconButton::new(
                        format!("sftp-{slug}-local-refresh"),
                        IconName::RefreshCw,
                        ct,
                    )
                    .box_size(22.0)
                    .icon_size(ICON_SM)
                    .tooltip(view.msg(SftpKey::TooltipRefreshLocal))
                    .motion(motion)
                    .on_click(dispatch(sink, SftpUiMsg::RefreshLocal(key))),
                ),
        )
        .into_any_element()
}

/// Renders the clickable Windows logical drive switcher strip (`C:`, `D:`, `E:`, ...) directly
/// below the local path bar when logical drives are present (hidden on Unix/macOS).
fn render_local_drives_bar(
    snap: &SftpInstanceSnapshot,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> Option<AnyElement> {
    if snap.local_drives.is_empty() {
        return None;
    }
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();
    let key = snap.key;
    let slug = key.id_slug();

    let mut chips = div()
        .id(SharedString::from(format!("sftp-{slug}-drives-scroll")))
        .flex_1()
        .min_w_0()
        .overflow_x_scroll()
        .flex()
        .items_center()
        .gap(px(4.0))
        .smooth_scroll();

    for (idx, drive) in snap.local_drives.iter().enumerate() {
        let label = drive_chip_label(drive);
        let drive_display = drive.display().to_string();
        let is_active = !snap.local_showing_drives && path_matches_drive(&snap.local_dir, drive);
        chips = chips.child(
            Chip::new(format!("sftp-{slug}-drive-{idx}"), label, ct)
                .size(ControlSize::Xs)
                .active(is_active)
                .tooltip(view.fmt(SftpKey::tooltip_switch_drive(&drive_display)))
                .motion(motion)
                .on_click(dispatch(
                    sink,
                    SftpUiMsg::NavigateLocal {
                        key,
                        path: drive.clone(),
                    },
                )),
        );
    }

    Some(
        div()
            .w_full()
            .flex_shrink_0()
            .px(px(10.0))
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
                    .whitespace_nowrap()
                    .child(view.msg(SftpKey::LocalDrivesTitle)),
            )
            .child(chips)
            .into_any_element(),
    )
}

fn render_remote_nav_bar(
    snap: &SftpInstanceSnapshot,
    compact: bool,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();
    let key = snap.key;
    let slug = key.id_slug();
    let crumbs = remote_breadcrumbs(&snap.remote_dir);
    let max_visible_crumbs = if compact { 3 } else { 5 };
    let collapsed_middle = crumbs.len() > max_visible_crumbs;

    let mut crumb_labels: Vec<SharedString> = Vec::with_capacity(max_visible_crumbs + 1);
    let mut crumb_targets: Vec<Option<String>> = Vec::with_capacity(max_visible_crumbs + 1);

    if collapsed_middle {
        let tail_start = crumbs.len() - (max_visible_crumbs - 1);
        crumb_labels.push(SharedString::from(crumbs[0].0.clone()));
        crumb_targets.push(Some(crumbs[0].1.clone()));
        crumb_labels.push(SharedString::new_static("…"));
        crumb_targets.push(None);
        for (lbl, path) in crumbs.iter().skip(tail_start) {
            crumb_labels.push(SharedString::from(lbl.clone()));
            crumb_targets.push(Some(path.clone()));
        }
    } else {
        for (lbl, path) in crumbs {
            crumb_labels.push(SharedString::from(lbl));
            crumb_targets.push(Some(path));
        }
    }

    let current_remote_for_crumb = snap.remote_dir.clone();
    let sink_crumb = Rc::clone(sink);
    let breadcrumbs = BreadcrumbBar::new(
        format!("sftp-{slug}-breadcrumbs"),
        crumb_labels,
        IconName::ChevronRight,
        ct,
    )
    .scroll_safe()
    .segment_max_width(if compact { 100.0 } else { 140.0 })
    .on_click(move |idx, window, cx| {
        if let Some(target_opt) = crumb_targets.get(idx) {
            let msg = match target_opt {
                Some(path) => SftpUiMsg::NavigateRemote {
                    key,
                    path: path.clone(),
                },
                None => SftpUiMsg::FocusInput {
                    key,
                    input: SftpActiveInput::RemotePath,
                    initial: current_remote_for_crumb.clone(),
                },
            };
            sink_crumb(ACTIONS.message(msg), window, cx);
        }
    });

    let crumb_scroll = div()
        .id(SharedString::from(format!("sftp-{slug}-crumbs")))
        .h(px(24.0))
        .flex()
        .items_center()
        .min_w_0()
        .flex_1()
        .overflow_x_scroll()
        .child(breadcrumbs)
        .smooth_scroll();

    let mut left_group = div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .min_w_0()
        .flex_1()
        .overflow_hidden();

    if !compact {
        left_group = left_group.child(
            div()
                .text_size(ui_rem(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.accent)
                .whitespace_nowrap()
                .flex_shrink_0()
                .child(view.msg(SftpKey::PaneRemote)),
        );
    }
    left_group = left_group.child(crumb_scroll);

    let is_pinned = snap.current_dir_bookmark().is_some();
    let current_remote = snap.remote_dir.clone();
    let mut nav_btns = div()
        .flex()
        .items_center()
        .gap(px(2.0))
        .flex_shrink_0()
        .child(
            IconButton::new(format!("sftp-{slug}-remote-pin"), IconName::Bookmark, ct)
                .box_size(22.0)
                .icon_size(ICON_SM)
                .active(is_pinned)
                .tooltip(view.msg(if is_pinned {
                    SftpKey::ActionUnpinBookmark
                } else {
                    SftpKey::ActionPinBookmark
                }))
                .motion(motion)
                .on_click(dispatch(sink, SftpUiMsg::TogglePinCurrentDir(key))),
        )
        .child(
            IconButton::new(format!("sftp-{slug}-remote-up"), IconName::ArrowUp, ct)
                .box_size(22.0)
                .icon_size(ICON_SM)
                .disabled(snap.remote_dir == "/")
                .tooltip(view.msg(SftpKey::ActionUp))
                .motion(motion)
                .on_click(dispatch(sink, SftpUiMsg::RemoteUp(key))),
        )
        .child(
            IconButton::new(format!("sftp-{slug}-remote-home"), IconName::Home, ct)
                .box_size(22.0)
                .icon_size(ICON_SM)
                .tooltip(view.msg(SftpKey::ActionHome))
                .motion(motion)
                .on_click(dispatch(sink, SftpUiMsg::RemoteHome(key))),
        )
        .child(
            IconButton::new(format!("sftp-{slug}-remote-editpath"), IconName::Edit, ct)
                .box_size(22.0)
                .icon_size(ICON_SM)
                .tooltip(view.msg(SftpKey::TooltipEditPath))
                .motion(motion)
                .on_click(dispatch(
                    sink,
                    SftpUiMsg::FocusInput {
                        key,
                        input: SftpActiveInput::RemotePath,
                        initial: current_remote,
                    },
                )),
        )
        .child(
            IconButton::new(
                format!("sftp-{slug}-remote-refresh"),
                IconName::RefreshCw,
                ct,
            )
            .box_size(22.0)
            .icon_size(ICON_SM)
            .tooltip(view.msg(SftpKey::TooltipRefreshRemote))
            .motion(motion)
            .on_click(dispatch(sink, SftpUiMsg::RefreshRemote(key))),
        );

    if compact {
        let cur_search = snap.search_query.clone();
        nav_btns = nav_btns
            .child(
                IconButton::new(format!("sftp-{slug}-drw-rsearch"), IconName::FileSearch, ct)
                    .box_size(22.0)
                    .icon_size(ICON_SM)
                    .active(snap.remote_search.open)
                    .tooltip(view.msg(SftpKey::TooltipRemoteSearch))
                    .motion(motion)
                    .on_click(dispatch(sink, SftpUiMsg::ToggleRemoteSearch(key))),
            )
            .child(
                IconButton::new(format!("sftp-{slug}-drw-search"), IconName::Filter, ct)
                    .box_size(22.0)
                    .icon_size(ICON_SM)
                    .active(!cur_search.is_empty())
                    .tooltip(view.msg(SftpKey::TooltipSearch))
                    .motion(motion)
                    .on_click(dispatch(
                        sink,
                        SftpUiMsg::FocusInput {
                            key,
                            input: SftpActiveInput::SearchFilter,
                            initial: cur_search,
                        },
                    )),
            )
            .child(
                IconButton::new(
                    format!("sftp-{slug}-drw-hidden"),
                    if snap.show_hidden {
                        IconName::Eye
                    } else {
                        IconName::EyeOff
                    },
                    ct,
                )
                .box_size(22.0)
                .icon_size(ICON_SM)
                .active(snap.show_hidden)
                .tooltip(view.msg(if snap.show_hidden {
                    SftpKey::ActionHiddenShow
                } else {
                    SftpKey::ActionHiddenHide
                }))
                .motion(motion)
                .on_click(dispatch(sink, SftpUiMsg::ToggleShowHidden(key))),
            );
    }

    div()
        .w_full()
        .h(px(36.0))
        .flex_shrink_0()
        .px(ui_rem(if compact { 8.0 } else { 10.0 }))
        .bg(theme.pane_header_bg)
        .border_b_1()
        .border_color(theme.divider_hairline)
        .flex()
        .items_center()
        .justify_between()
        .gap(px(4.0))
        .child(left_group)
        .child(nav_btns)
        .into_any_element()
}

fn render_local_file_list(
    cached: &SftpCachedRenderSnap,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let snap = cached.snap.as_ref();
    let theme = view.theme.as_ref();
    let key = snap.key;
    let slug = key.id_slug();
    let show_modified = view.viewport_metrics().is_at_least_design_width(660.0);

    let mut header = div()
        .w_full()
        .h(px(26.0))
        .flex_shrink_0()
        .px(px(10.0))
        .border_b_1()
        .border_color(theme.divider_hairline)
        .flex()
        .items_center()
        .gap(px(8.0))
        .child(sort_header_cell(
            format!("sftp-{slug}-lsort-name"),
            view.msg(SftpKey::ColName),
            SortColumn::Name,
            snap.sort_column,
            snap.sort_ascending,
            theme,
            dispatch(sink, SftpUiMsg::SetSort(key, SortColumn::Name)),
            true,
        ))
        .child(sort_header_cell(
            format!("sftp-{slug}-lsort-size"),
            view.msg(SftpKey::ColSize),
            SortColumn::Size,
            snap.sort_column,
            snap.sort_ascending,
            theme,
            dispatch(sink, SftpUiMsg::SetSort(key, SortColumn::Size)),
            false,
        ));
    if show_modified {
        header = header.child(sort_header_cell(
            format!("sftp-{slug}-lsort-mod"),
            view.msg(SftpKey::ColModified),
            SortColumn::Modified,
            snap.sort_column,
            snap.sort_ascending,
            theme,
            dispatch(sink, SftpUiMsg::SetSort(key, SortColumn::Modified)),
            false,
        ));
    }
    header = header.child(
        div()
            .w(ui_rem(COL_ACTION_WIDTH * 2.0 + 2.0))
            .flex_shrink_0(),
    );

    let list_el: AnyElement = if snap.local_loading && snap.local_entries.is_empty() {
        div()
            .id(SharedString::from(format!("sftp-{slug}-local-scroll")))
            .flex_1()
            .min_h_0()
            .w_full()
            .px(px(FILE_LIST_PAD_X_PX))
            .py(px(FILE_LIST_PAD_Y_PX))
            .child(empty_notice(
                view.msg(SftpKey::Loading),
                Some(IconName::RefreshCw),
                view,
            ))
            .into_any_element()
    } else if let Some(ref err) = snap.local_error {
        div()
            .id(SharedString::from(format!("sftp-{slug}-local-scroll")))
            .flex_1()
            .min_h_0()
            .w_full()
            .px(px(FILE_LIST_PAD_X_PX))
            .py(px(FILE_LIST_PAD_Y_PX))
            .child(empty_notice(err.clone(), Some(IconName::AlertCircle), view))
            .into_any_element()
    } else if cached.visible_local.is_empty() {
        let (msg, empty_icon) = if snap.local_entries.is_empty() {
            if snap.local_showing_drives {
                (view.msg(SftpKey::EmptyNoDrives), IconName::Monitor)
            } else {
                (view.msg(SftpKey::EmptyDir), IconName::Folder)
            }
        } else {
            (view.msg(SftpKey::EmptyNoMatches), IconName::Folder)
        };
        let sink_rclick = Rc::clone(sink);
        div()
            .id(SharedString::from(format!("sftp-{slug}-local-scroll")))
            .flex_1()
            .min_h_0()
            .w_full()
            .px(px(FILE_LIST_PAD_X_PX))
            .py(px(FILE_LIST_PAD_Y_PX))
            .on_mouse_down(
                MouseButton::Right,
                move |ev: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    sink_rclick(
                        ACTIONS.message(SftpUiMsg::OpenLocalContextMenu {
                            key,
                            target_path: None,
                            anchor_x: f32::from(ev.position.x),
                            anchor_y: f32::from(ev.position.y),
                        }),
                        window,
                        cx,
                    );
                },
            )
            .child(empty_notice(msg, Some(empty_icon), view))
            .into_any_element()
    } else {
        let snap_arc = Arc::clone(&cached.snap);
        let vis_arc = Arc::clone(&cached.visible_local);
        let row_count = vis_arc.len();
        let initially_selected: Rc<[bool]> = vis_arc
            .iter()
            .map(|&entry_idx| {
                snap_arc
                    .local_entries
                    .get(entry_idx)
                    .is_some_and(|e| snap_arc.is_local_selected(&e.path))
            })
            .collect::<Vec<_>>()
            .into();
        let theme_arc = Arc::clone(view.theme);
        let motion = view.effective_motion();
        let open_tip = view.msg(if snap.local_showing_drives {
            SftpKey::TooltipOpenDrive
        } else {
            SftpKey::TooltipOpenFolder
        });
        let upload_tip = view.msg(SftpKey::TooltipUpload);
        let sink_rc = Rc::clone(sink);
        let marquee_fill = theme.accent.alpha(0.16);
        let marquee_border = theme.accent.alpha(0.75);
        let marquee_enabled = !snap.local_showing_drives;

        let snap_marquee = Arc::clone(&cached.snap);
        let vis_marquee = Arc::clone(&cached.visible_local);
        let sink_marquee = Rc::clone(sink);
        let sink_empty_click = Rc::clone(sink);
        let sink_empty_rclick = Rc::clone(sink);
        let scroll_id = SharedString::from(format!("sftp-{slug}-local-scroll"));

        MarqueeFileListElement::new(
            SharedString::from(format!("sftp-{slug}-local-marquee")),
            row_count,
            initially_selected,
            marquee_fill,
            marquee_border,
            marquee_enabled,
            move |base_indices, hit_indices, mode, window, cx| {
                let ordered: Vec<Option<PathBuf>> = vis_marquee
                    .iter()
                    .map(|&ei| {
                        snap_marquee.local_entries.get(ei).and_then(|e| {
                            is_selectable_local_entry(&e.name, &e.path).then(|| e.path.clone())
                        })
                    })
                    .collect();
                let base_set: HashSet<PathBuf> = base_indices
                    .iter()
                    .filter_map(|&idx| ordered.get(idx).and_then(Clone::clone))
                    .collect();
                let (paths, primary, anchor) =
                    compute_marquee_selection(&ordered, hit_indices, &base_set, mode);
                sink_marquee(
                    ACTIONS.message(SftpUiMsg::SetLocalSelection {
                        key,
                        paths,
                        primary,
                        anchor,
                    }),
                    window,
                    cx,
                );
            },
            move |window, cx| {
                sink_empty_click(
                    ACTIONS.message(SftpUiMsg::FocusBrowserPane {
                        key,
                        pane: SftpPaneFocus::Local,
                    }),
                    window,
                    cx,
                );
                sink_empty_click(
                    ACTIONS.message(SftpUiMsg::ClearLocalSelection(key)),
                    window,
                    cx,
                );
            },
            move |pos, window, cx| {
                sink_empty_rclick(
                    ACTIONS.message(SftpUiMsg::OpenLocalContextMenu {
                        key,
                        target_path: None,
                        anchor_x: f32::from(pos.x),
                        anchor_y: f32::from(pos.y),
                    }),
                    window,
                    cx,
                );
            },
            move |scroll_handle, _drag_origin_hit, suppress_click| {
                VirtualList::uniform_item(
                    scroll_id,
                    row_count,
                    ui_rem(FILE_ROW_HEIGHT_DESIGN),
                    move |idx, _, _| {
                        let Some(&entry_idx) = vis_arc.get(idx) else {
                            return div().into_any_element();
                        };
                        let Some(entry) = snap_arc.local_entries.get(entry_idx) else {
                            return div().into_any_element();
                        };
                        render_local_row(
                            snap_arc.as_ref(),
                            entry,
                            idx,
                            show_modified,
                            theme_arc.as_ref(),
                            motion,
                            &open_tip,
                            &upload_tip,
                            &suppress_click,
                            &sink_rc,
                        )
                    },
                )
                .track_scroll(scroll_handle)
                .row_gap(px(FILE_LIST_ROW_GAP_PX))
                .motion(motion)
                .flex_1()
                .min_h_0()
                .w_full()
                .px(px(FILE_LIST_PAD_X_PX))
                .py(px(FILE_LIST_PAD_Y_PX))
                .into_any_element()
            },
        )
        .into_any_element()
    };

    div()
        .flex_1()
        .min_h_0()
        .w_full()
        .flex()
        .flex_col()
        .child(header)
        .child(list_el)
        .into_any_element()
}

#[allow(
    clippy::too_many_arguments,
    reason = "local file row renderer receives snapshot, entry, index, column flag, theme, motion, tooltips, click suppressor, and sink"
)]
fn render_local_row(
    snap: &SftpInstanceSnapshot,
    entry: &LocalEntry,
    idx: usize,
    show_modified: bool,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    open_tip: &SharedString,
    upload_tip: &SharedString,
    suppress_click: &Rc<Cell<bool>>,
    sink: &HostActionSink,
) -> AnyElement {
    let key = snap.key;
    let slug = key.id_slug();
    let selectable =
        !snap.local_showing_drives && is_selectable_local_entry(&entry.name, &entry.path);
    let selected = selectable && snap.is_local_selected(&entry.path);
    let showing_drives = snap.local_showing_drives;
    let is_dir = entry.is_dir;

    let size_text = if entry.is_dir {
        "—".to_string()
    } else {
        format_bytes(entry.size)
    };

    let action_el = if entry.is_dir {
        row_action_button(
            format!("sftp-{slug}-lopen-{idx}"),
            IconName::FolderOpen,
            open_tip.clone(),
            theme,
            motion,
            dispatch(
                sink,
                SftpUiMsg::NavigateLocal {
                    key,
                    path: entry.path.clone(),
                },
            ),
        )
    } else if snap.connection.is_connected() {
        row_action_button(
            format!("sftp-{slug}-lup-{idx}"),
            IconName::Upload,
            upload_tip.clone(),
            theme,
            motion,
            dispatch(
                sink,
                SftpUiMsg::UploadPath {
                    key,
                    local_path: entry.path.clone(),
                },
            ),
        )
    } else {
        div()
            .w(ui_rem(COL_ACTION_WIDTH))
            .flex_shrink_0()
            .into_any_element()
    };

    let mut trailing = div().flex().items_center().gap(px(8.0)).child(
        div()
            .w(ui_rem(COL_SIZE_WIDTH))
            .font_family(platform_mono_font())
            .text_size(ui_rem(11.0))
            .text_color(theme.text_muted)
            .text_right()
            .whitespace_nowrap()
            .overflow_hidden()
            .flex_shrink_0()
            .child(SharedString::from(size_text)),
    );
    if show_modified {
        trailing = trailing.child(
            div()
                .w(ui_rem(COL_MODIFIED_WIDTH))
                .font_family(platform_mono_font())
                .text_size(ui_rem(10.5))
                .text_color(theme.text_muted)
                .whitespace_nowrap()
                .overflow_hidden()
                .flex_shrink_0()
                .child(SharedString::from(format_mtime(entry.modified_secs))),
        );
    }
    trailing = trailing.child(action_el);

    let row_icon = if snap.local_showing_drives {
        IconName::Monitor
    } else {
        icon_for_local_entry(entry.is_dir, &entry.name)
    };

    let path_for_click = entry.path.clone();
    let suppress_rc = Rc::clone(suppress_click);
    let sink_click = Rc::clone(sink);
    let path_for_rclick = entry.path.clone();
    let sink_rclick = Rc::clone(sink);
    let ct = theme.components;
    let row_metrics = DensityMetrics::COMPACT;
    let name_str = SharedString::from(entry.name.clone());
    let row_id =
        ElementId::NamedInteger(SharedString::from(format!("sftp-{slug}-lrow")), idx as u64);

    let row_el = with_hover_motion(
        ElementId::NamedInteger(
            SharedString::from(format!("sftp-{slug}-lrow-hover")),
            idx as u64,
        ),
        true,
        &motion,
        move |hover_t| {
            let base_bg = if selected {
                ct.accent_subtle
            } else {
                transparent_black()
            };
            let hover_bg = if selected {
                ct.accent_subtle_hover()
            } else {
                ct.control_hover
            };
            let bg = lerp_hsla(base_bg, hover_bg, hover_t);
            let title_fg = if selected {
                lerp_hsla(ct.text, ct.accent, 0.35)
            } else {
                ct.text
            };
            let base_icon_fg = if selected {
                ct.accent
            } else {
                ct.text_muted.alpha(row_metrics.list_row_icon_alpha)
            };
            let hover_icon_fg = if selected { ct.accent } else { ct.text };
            let icon_fg = lerp_hsla(base_icon_fg, hover_icon_fg, hover_t);

            div()
                .id(row_id)
                .relative()
                .w_full()
                .h_full()
                .min_w(ui_rem(0.0))
                .overflow_hidden()
                .px(ui_rem(row_metrics.list_row_px))
                .rounded(ui_rem(ct.radius_sm))
                .bg(bg)
                .when(ct.high_contrast, |d| {
                    d.border_1().border_color(if selected {
                        ct.accent
                    } else {
                        transparent_black()
                    })
                })
                .flex()
                .items_center()
                .gap(ui_rem(8.0))
                .cursor_pointer()
                .on_click(move |ev: &ClickEvent, window, cx| {
                    if suppress_rc.get() {
                        return;
                    }
                    let mods = SelectionModifiers::from_gpui(ev.modifiers());
                    if showing_drives
                        || (is_dir && ev.click_count() >= 2 && !mods.toggle && !mods.range)
                    {
                        sink_click(
                            ACTIONS.message(SftpUiMsg::NavigateLocal {
                                key,
                                path: path_for_click.clone(),
                            }),
                            window,
                            cx,
                        );
                    } else if selectable {
                        sink_click(
                            ACTIONS.message(SftpUiMsg::ClickLocalRow {
                                key,
                                path: path_for_click.clone(),
                                modifiers: mods,
                            }),
                            window,
                            cx,
                        );
                    }
                })
                .on_mouse_down(
                    MouseButton::Right,
                    move |ev: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        if !showing_drives && !selectable {
                            return;
                        }
                        let target = selectable.then(|| path_for_rclick.clone());
                        sink_rclick(
                            ACTIONS.message(SftpUiMsg::OpenLocalContextMenu {
                                key,
                                target_path: target,
                                anchor_x: f32::from(ev.position.x),
                                anchor_y: f32::from(ev.position.y),
                            }),
                            window,
                            cx,
                        );
                    },
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(ui_rem(0.0))
                        .flex()
                        .items_center()
                        .gap(ui_rem(8.0))
                        .overflow_hidden()
                        .child(
                            render_icon(row_icon, row_metrics.list_row_icon, icon_fg)
                                .flex_shrink_0(),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(ui_rem(0.0))
                                .text_size(ui_rem(row_metrics.list_row_title_font))
                                .font_weight(if selected {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .text_color(title_fg)
                                .whitespace_nowrap()
                                .truncate()
                                .child(name_str),
                        ),
                )
                .child(div().flex_shrink_0().child(trailing))
        },
    );

    if entry.is_dir {
        let drop_target = entry.path.clone();
        let drop_tint = theme.accent_subtle_bg;
        let accent = theme.accent;
        let sink_drop = Rc::clone(sink);
        div()
            .id(ElementId::NamedInteger(
                SharedString::from(format!("sftp-{slug}-ldrop")),
                idx as u64,
            ))
            .w_full()
            .h_full()
            .rounded(px(theme.components.radius_sm))
            .can_drop(|value, _, _| value.is::<RemoteDragPayload>())
            .drag_over::<RemoteDragPayload>(move |style, _, _, _| {
                style.bg(drop_tint).border_1().border_color(accent)
            })
            .on_drop::<RemoteDragPayload>(move |payload, window, cx| {
                cx.stop_propagation();
                sink_drop(
                    ACTIONS.message(SftpUiMsg::DropRemoteToLocalDir {
                        source_key: payload.source_key,
                        entries: payload.entries.clone(),
                        target_dir: drop_target.clone(),
                    }),
                    window,
                    cx,
                );
            })
            .child(row_el)
            .into_any_element()
    } else {
        div().w_full().h_full().child(row_el).into_any_element()
    }
}

fn render_remote_file_list(
    cached: &SftpCachedRenderSnap,
    compact: bool,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let snap = cached.snap.as_ref();
    let theme = view.theme.as_ref();
    let key = snap.key;
    let slug = key.id_slug();
    let metrics = view.viewport_metrics();
    let show_perms = !compact && metrics.is_at_least_design_width(860.0);
    let show_modified = !compact && metrics.is_at_least_design_width(660.0);

    let mut header = div()
        .w_full()
        .h(px(26.0))
        .flex_shrink_0()
        .px(px(10.0))
        .border_b_1()
        .border_color(theme.divider_hairline)
        .flex()
        .items_center()
        .gap(px(8.0))
        .child(sort_header_cell(
            format!("sftp-{slug}-rsort-name"),
            view.msg(SftpKey::ColName),
            SortColumn::Name,
            snap.sort_column,
            snap.sort_ascending,
            theme,
            dispatch(sink, SftpUiMsg::SetSort(key, SortColumn::Name)),
            true,
        ))
        .child(sort_header_cell(
            format!("sftp-{slug}-rsort-size"),
            view.msg(SftpKey::ColSize),
            SortColumn::Size,
            snap.sort_column,
            snap.sort_ascending,
            theme,
            dispatch(sink, SftpUiMsg::SetSort(key, SortColumn::Size)),
            false,
        ));

    if show_perms {
        header = header.child(sort_header_cell(
            format!("sftp-{slug}-rsort-perms"),
            view.msg(SftpKey::ColPerms),
            SortColumn::Permissions,
            snap.sort_column,
            snap.sort_ascending,
            theme,
            dispatch(sink, SftpUiMsg::SetSort(key, SortColumn::Permissions)),
            false,
        ));
    }
    if show_modified {
        header = header.child(sort_header_cell(
            format!("sftp-{slug}-rsort-mod"),
            view.msg(SftpKey::ColModified),
            SortColumn::Modified,
            snap.sort_column,
            snap.sort_ascending,
            theme,
            dispatch(sink, SftpUiMsg::SetSort(key, SortColumn::Modified)),
            false,
        ));
    }
    header = header.child(
        div()
            .w(ui_rem(COL_ACTION_WIDTH * 2.0 + 2.0))
            .flex_shrink_0(),
    );

    let list_el: AnyElement = if snap.remote_loading && snap.remote_entries.is_empty() {
        div()
            .id(SharedString::from(format!("sftp-{slug}-remote-scroll")))
            .flex_1()
            .min_h_0()
            .w_full()
            .px(px(FILE_LIST_PAD_X_PX))
            .py(px(FILE_LIST_PAD_Y_PX))
            .child(empty_notice(
                view.msg(SftpKey::Loading),
                Some(IconName::RefreshCw),
                view,
            ))
            .into_any_element()
    } else if let Some(ref err) = snap.remote_error {
        div()
            .id(SharedString::from(format!("sftp-{slug}-remote-scroll")))
            .flex_1()
            .min_h_0()
            .w_full()
            .px(px(FILE_LIST_PAD_X_PX))
            .py(px(FILE_LIST_PAD_Y_PX))
            .child(empty_notice(err.clone(), Some(IconName::AlertCircle), view))
            .into_any_element()
    } else if cached.visible_remote.is_empty() {
        let msg = view.msg(if snap.remote_entries.is_empty() {
            SftpKey::EmptyDir
        } else {
            SftpKey::EmptyNoMatches
        });
        let sink_rclick = Rc::clone(sink);
        div()
            .id(SharedString::from(format!("sftp-{slug}-remote-scroll")))
            .flex_1()
            .min_h_0()
            .w_full()
            .px(px(FILE_LIST_PAD_X_PX))
            .py(px(FILE_LIST_PAD_Y_PX))
            .on_mouse_down(
                MouseButton::Right,
                move |ev: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    sink_rclick(
                        ACTIONS.message(SftpUiMsg::OpenRemoteContextMenu {
                            key,
                            target_path: None,
                            anchor_x: f32::from(ev.position.x),
                            anchor_y: f32::from(ev.position.y),
                        }),
                        window,
                        cx,
                    );
                },
            )
            .child(empty_notice(msg, Some(IconName::Folder), view))
            .into_any_element()
    } else {
        let snap_arc = Arc::clone(&cached.snap);
        let vis_arc = Arc::clone(&cached.visible_remote);
        let row_count = vis_arc.len();
        let initially_selected: Rc<[bool]> = vis_arc
            .iter()
            .map(|&entry_idx| {
                snap_arc.remote_entries.get(entry_idx).is_some_and(|e| {
                    is_selectable_remote_entry(&e.name, &e.path)
                        && snap_arc.is_remote_selected(&e.path)
                })
            })
            .collect::<Vec<_>>()
            .into();
        let theme_arc = Arc::clone(view.theme);
        let motion = view.effective_motion();
        let open_tip = view.msg(SftpKey::TooltipOpenFolder);
        let preview_tip = view.msg(SftpKey::TooltipPreview);
        let download_tip = view.msg(SftpKey::TooltipDownload);
        let sink_rc = Rc::clone(sink);
        let marquee_fill = theme.accent.alpha(0.16);
        let marquee_border = theme.accent.alpha(0.75);

        let snap_marquee = Arc::clone(&cached.snap);
        let vis_marquee = Arc::clone(&cached.visible_remote);
        let sink_marquee = Rc::clone(sink);
        let sink_empty_click = Rc::clone(sink);
        let sink_empty_rclick = Rc::clone(sink);
        let scroll_id = SharedString::from(format!("sftp-{slug}-remote-scroll"));

        MarqueeFileListElement::new(
            SharedString::from(format!("sftp-{slug}-remote-marquee")),
            row_count,
            initially_selected,
            marquee_fill,
            marquee_border,
            true,
            move |base_indices, hit_indices, mode, window, cx| {
                let ordered: Vec<Option<String>> = vis_marquee
                    .iter()
                    .map(|&ei| {
                        snap_marquee.remote_entries.get(ei).and_then(|e| {
                            is_selectable_remote_entry(&e.name, &e.path).then(|| e.path.clone())
                        })
                    })
                    .collect();
                let base_set: HashSet<String> = base_indices
                    .iter()
                    .filter_map(|&idx| ordered.get(idx).and_then(Clone::clone))
                    .collect();
                let (paths, primary, anchor) =
                    compute_marquee_selection(&ordered, hit_indices, &base_set, mode);
                sink_marquee(
                    ACTIONS.message(SftpUiMsg::SetRemoteSelection {
                        key,
                        paths,
                        primary,
                        anchor,
                    }),
                    window,
                    cx,
                );
            },
            move |window, cx| {
                sink_empty_click(
                    ACTIONS.message(SftpUiMsg::FocusBrowserPane {
                        key,
                        pane: SftpPaneFocus::Remote,
                    }),
                    window,
                    cx,
                );
                sink_empty_click(
                    ACTIONS.message(SftpUiMsg::ClearRemoteSelection(key)),
                    window,
                    cx,
                );
            },
            move |pos, window, cx| {
                sink_empty_rclick(
                    ACTIONS.message(SftpUiMsg::OpenRemoteContextMenu {
                        key,
                        target_path: None,
                        anchor_x: f32::from(pos.x),
                        anchor_y: f32::from(pos.y),
                    }),
                    window,
                    cx,
                );
            },
            move |scroll_handle, drag_origin_hit, suppress_click| {
                VirtualList::uniform_item(
                    scroll_id,
                    row_count,
                    ui_rem(FILE_ROW_HEIGHT_DESIGN),
                    move |idx, _, _| {
                        let Some(&entry_idx) = vis_arc.get(idx) else {
                            return div().into_any_element();
                        };
                        let Some(entry) = snap_arc.remote_entries.get(entry_idx) else {
                            return div().into_any_element();
                        };
                        render_remote_row(
                            snap_arc.as_ref(),
                            entry,
                            idx,
                            show_perms,
                            show_modified,
                            &theme_arc,
                            motion,
                            &open_tip,
                            &preview_tip,
                            &download_tip,
                            &drag_origin_hit,
                            &suppress_click,
                            &sink_rc,
                        )
                    },
                )
                .track_scroll(scroll_handle)
                .row_gap(px(FILE_LIST_ROW_GAP_PX))
                .motion(motion)
                .flex_1()
                .min_h_0()
                .w_full()
                .px(px(FILE_LIST_PAD_X_PX))
                .py(px(FILE_LIST_PAD_Y_PX))
                .into_any_element()
            },
        )
        .into_any_element()
    };

    div()
        .flex_1()
        .min_h_0()
        .w_full()
        .flex()
        .flex_col()
        .child(header)
        .child(list_el)
        .into_any_element()
}

#[allow(
    clippy::too_many_arguments,
    reason = "remote file row renderer receives snapshot, entry, index, column visibility flags, theme, motion, tooltips, drag/marquee flags, and action sink"
)]
fn render_remote_row(
    snap: &SftpInstanceSnapshot,
    entry: &SftpDirEntry,
    idx: usize,
    show_perms: bool,
    show_modified: bool,
    theme_arc: &Arc<ResolvedTheme>,
    motion: MotionPolicy,
    open_tip: &SharedString,
    preview_tip: &SharedString,
    download_tip: &SharedString,
    drag_origin_hit: &Rc<Cell<bool>>,
    suppress_click: &Rc<Cell<bool>>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = theme_arc.as_ref();
    let key = snap.key;
    let slug = key.id_slug();
    let selectable = is_selectable_remote_entry(&entry.name, &entry.path);
    let selected = selectable && snap.is_remote_selected(&entry.path);
    let is_dir = entry.metadata.kind == SftpFileKind::Directory;

    let icon = icon_for_remote_entry(entry);
    let size_text = if is_dir {
        "—".to_string()
    } else {
        format_bytes(entry.metadata.size)
    };
    let perms_text = format_permissions_rwx(entry.metadata.permissions);

    let mut trailing = div().flex().items_center().gap(px(8.0)).child(
        div()
            .w(ui_rem(COL_SIZE_WIDTH))
            .font_family(platform_mono_font())
            .text_size(ui_rem(11.0))
            .text_color(theme.text_muted)
            .text_right()
            .whitespace_nowrap()
            .overflow_hidden()
            .flex_shrink_0()
            .child(SharedString::from(size_text)),
    );

    if show_perms {
        trailing = trailing.child(
            div()
                .w(ui_rem(COL_PERMS_WIDTH))
                .font_family(platform_mono_font())
                .text_size(ui_rem(10.5))
                .text_color(theme.text_muted)
                .whitespace_nowrap()
                .overflow_hidden()
                .flex_shrink_0()
                .child(SharedString::from(perms_text)),
        );
    }
    if show_modified {
        trailing = trailing.child(
            div()
                .w(ui_rem(COL_MODIFIED_WIDTH))
                .font_family(platform_mono_font())
                .text_size(ui_rem(10.5))
                .text_color(theme.text_muted)
                .whitespace_nowrap()
                .overflow_hidden()
                .flex_shrink_0()
                .child(SharedString::from(format_mtime(entry.metadata.mtime))),
        );
    }

    let action_el = if is_dir {
        row_action_button(
            format!("sftp-{slug}-ropen-{idx}"),
            IconName::FolderOpen,
            open_tip.clone(),
            theme,
            motion,
            dispatch(
                sink,
                SftpUiMsg::NavigateRemote {
                    key,
                    path: entry.path.clone(),
                },
            ),
        )
    } else {
        div()
            .flex()
            .items_center()
            .gap(px(2.0))
            .child(row_action_button(
                format!("sftp-{slug}-rprev-{idx}"),
                IconName::Eye,
                preview_tip.clone(),
                theme,
                motion,
                dispatch(
                    sink,
                    SftpUiMsg::PreviewRemoteFile {
                        key,
                        entry: entry.clone(),
                    },
                ),
            ))
            .child(row_action_button(
                format!("sftp-{slug}-rdl-{idx}"),
                IconName::Download,
                download_tip.clone(),
                theme,
                motion,
                dispatch(
                    sink,
                    SftpUiMsg::DownloadEntry {
                        key,
                        entry: entry.clone(),
                    },
                ),
            ))
            .into_any_element()
    };
    trailing = trailing.child(action_el);

    // Drag-out carries ALL selected entries when dragging a selected row, or this single entry.
    let drag_entries = if selected {
        let sel = snap.selected_remote_entries();
        if sel.is_empty() {
            vec![entry.clone()]
        } else {
            sel.into_iter().cloned().collect()
        }
    } else {
        vec![entry.clone()]
    };
    let drag_payload = RemoteDragPayload {
        source_key: key,
        entries: drag_entries,
    };
    let theme_for_drag = Arc::clone(theme_arc);
    let drag_hit_flag = Rc::clone(drag_origin_hit);
    let suppress_rc = Rc::clone(suppress_click);
    let entry_for_click = entry.clone();
    let sink_click = Rc::clone(sink);
    let path_for_rclick = entry.path.clone();
    let sink_rclick = Rc::clone(sink);
    let ct = theme.components;
    let row_metrics = DensityMetrics::COMPACT;
    let name_str = SharedString::from(entry.name.clone());
    let row_id =
        ElementId::NamedInteger(SharedString::from(format!("sftp-{slug}-rrow")), idx as u64);
    let drag_id =
        ElementId::NamedInteger(SharedString::from(format!("sftp-{slug}-rdrag")), idx as u64);

    let row = with_hover_motion(
        ElementId::NamedInteger(
            SharedString::from(format!("sftp-{slug}-rrow-hover")),
            idx as u64,
        ),
        true,
        &motion,
        move |hover_t| {
            let base_bg = if selected {
                ct.accent_subtle
            } else {
                transparent_black()
            };
            let hover_bg = if selected {
                ct.accent_subtle_hover()
            } else {
                ct.control_hover
            };
            let bg = lerp_hsla(base_bg, hover_bg, hover_t);
            let title_fg = if selected {
                lerp_hsla(ct.text, ct.accent, 0.35)
            } else {
                ct.text
            };
            let base_icon_fg = if selected {
                ct.accent
            } else {
                ct.text_muted.alpha(row_metrics.list_row_icon_alpha)
            };
            let hover_icon_fg = if selected { ct.accent } else { ct.text };
            let icon_fg = lerp_hsla(base_icon_fg, hover_icon_fg, hover_t);

            // Tight [icon + filename] box initiates GPUI drag-out transfer, while blank space to
            // the right of the filename and all metadata columns remain marquee-draggable (matching
            // Windows File Explorer Details view).
            let mut name_handle = div()
                .id(drag_id)
                .max_w_full()
                .min_w(ui_rem(0.0))
                .overflow_hidden()
                .flex()
                .items_center()
                .gap(ui_rem(8.0))
                .child(render_icon(icon, row_metrics.list_row_icon, icon_fg).flex_shrink_0())
                .child(
                    div()
                        .min_w(ui_rem(0.0))
                        .text_size(ui_rem(row_metrics.list_row_title_font))
                        .font_weight(if selected {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(title_fg)
                        .whitespace_nowrap()
                        .truncate()
                        .child(name_str),
                );
            if selectable {
                let drag_flag = Rc::clone(&drag_hit_flag);
                let theme_drag = Arc::clone(&theme_for_drag);
                name_handle = name_handle
                    .on_mouse_down(MouseButton::Left, move |ev: &MouseDownEvent, _, _| {
                        if ev.click_count == 1 {
                            drag_flag.set(true);
                        }
                    })
                    .on_drag(drag_payload, move |payload, _pos, _window, cx| {
                        cx.new(|_| RemoteDragPreviewView::from_payload(payload, &theme_drag))
                    });
            }

            div()
                .id(row_id)
                .relative()
                .w_full()
                .h_full()
                .min_w(ui_rem(0.0))
                .overflow_hidden()
                .px(ui_rem(row_metrics.list_row_px))
                .rounded(ui_rem(ct.radius_sm))
                .bg(bg)
                .when(ct.high_contrast, |d| {
                    d.border_1().border_color(if selected {
                        ct.accent
                    } else {
                        transparent_black()
                    })
                })
                .flex()
                .items_center()
                .gap(ui_rem(8.0))
                .cursor_pointer()
                .on_click(move |ev: &ClickEvent, window, cx| {
                    if suppress_rc.get() {
                        return;
                    }
                    let mods = SelectionModifiers::from_gpui(ev.modifiers());
                    if ev.click_count() >= 2 && !mods.toggle && !mods.range {
                        if is_dir {
                            sink_click(
                                ACTIONS.message(SftpUiMsg::NavigateRemote {
                                    key,
                                    path: entry_for_click.path.clone(),
                                }),
                                window,
                                cx,
                            );
                        } else if selectable {
                            sink_click(
                                ACTIONS.message(SftpUiMsg::PreviewRemoteFile {
                                    key,
                                    entry: entry_for_click.clone(),
                                }),
                                window,
                                cx,
                            );
                        }
                    } else if selectable {
                        sink_click(
                            ACTIONS.message(SftpUiMsg::ClickRemoteRow {
                                key,
                                path: entry_for_click.path.clone(),
                                modifiers: mods,
                            }),
                            window,
                            cx,
                        );
                    }
                })
                .on_mouse_down(
                    MouseButton::Right,
                    move |ev: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        if !selectable {
                            return;
                        }
                        sink_rclick(
                            ACTIONS.message(SftpUiMsg::OpenRemoteContextMenu {
                                key,
                                target_path: Some(path_for_rclick.clone()),
                                anchor_x: f32::from(ev.position.x),
                                anchor_y: f32::from(ev.position.y),
                            }),
                            window,
                            cx,
                        );
                    },
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(ui_rem(0.0))
                        .overflow_hidden()
                        .flex()
                        .items_center()
                        .child(name_handle),
                )
                .child(div().flex_shrink_0().child(trailing))
        },
    );

    div().w_full().h_full().child(row).into_any_element()
}

fn render_disconnected_panel(
    snap: &SftpInstanceSnapshot,
    compact: bool,
    live_sessions: &[(SessionId, String)],
    saved_profiles: &[SshProfile],
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();
    let key = snap.key;
    let slug = key.id_slug();

    let empty_hint = view.msg(if compact {
        SftpKey::EmptyNoSsh
    } else {
        SftpKey::EmptyStandalone
    });

    let mut panel = div()
        .id(SharedString::from(format!("sftp-{slug}-disc-scroll")))
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_y_scroll()
        .p(px(14.0))
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(
            EmptyState::new(view.msg(SftpKey::StatusDisconnected), ct)
                .description(empty_hint)
                .icon(IconName::FolderSync)
                .motion(motion),
        );

    let chip_max_w = if compact { 240.0 } else { 320.0 };

    if !live_sessions.is_empty() {
        let mut chips = div().w_full().flex().flex_wrap().gap(px(6.0));
        for (idx, (sid, addr)) in live_sessions.iter().enumerate() {
            chips = chips.child(
                Chip::new(format!("sftp-{slug}-live-{idx}"), addr.clone(), ct)
                    .size(ControlSize::Sm)
                    .icon(IconName::Server)
                    .active(true)
                    .max_width(chip_max_w)
                    .tooltip(addr.clone())
                    .motion(motion)
                    .on_click(dispatch(
                        sink,
                        SftpUiMsg::AttachBoundSession {
                            key,
                            session_id: *sid,
                        },
                    )),
            );
        }
        panel = panel.child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(SectionHeader::new(view.msg(SftpKey::LiveSessions), ct))
                .child(chips),
        );
    }

    if !saved_profiles.is_empty() {
        let mut hosts = div().w_full().flex().flex_wrap().gap(px(6.0));
        for (idx, profile) in saved_profiles.iter().take(16).enumerate() {
            hosts = hosts.child(
                Chip::new(
                    format!("sftp-{slug}-saved-{idx}"),
                    profile.display_name(),
                    ct,
                )
                .size(ControlSize::Sm)
                .icon(IconName::Server)
                .max_width(chip_max_w)
                .tooltip(profile.display_address())
                .motion(motion)
                .on_click(dispatch(
                    sink,
                    SftpUiMsg::ConnectStandaloneProfile {
                        key,
                        profile: Box::new(profile.clone()),
                    },
                )),
            );
        }
        panel = panel.child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(SectionHeader::new(view.msg(SftpKey::SavedHosts), ct))
                .child(hosts),
        );
    }

    panel.smooth_scroll().into_any_element()
}

fn render_transfer_queue(
    panel: &TransferPanelView<'_>,
    active_key: crate::state::SftpInstanceKey,
    connected: bool,
    compact: bool,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let transfers = panel.transfers;
    let history = panel.history;
    let expanded = panel.expanded;
    let show_history = panel.show_history;
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();
    let total_prog = compute_total_queue_progress(transfers);
    let active = total_prog.active_count;
    let has_finished = transfers.iter().any(|t| t.status.is_finished());
    let prefix = if compact { "drw" } else { "full" };

    let active_badge = (active > 0).then(|| view.fmt(SftpKey::queue_active(active)));

    let chevron_target = if expanded { 180.0 } else { 0.0 };
    let chevron_fg = theme.text_muted;
    let chevron = with_motion_value(
        SharedString::from(format!("sftp-{prefix}-queue-chevron")),
        div().flex().items_center().justify_center().flex_shrink_0(),
        chevron_target,
        &motion,
        SpringPreset::Snappy,
        MotionTokens::DEFAULT.fast,
        move |wrap, deg| {
            wrap.child(Icon::new(IconName::ChevronUp, 13.0, chevron_fg).rotate_deg(deg))
        },
    )
    .channel(MotionChannel::Control);

    let toggle_hover_bg = theme.control_hover_bg;
    let toggle_active_bg = theme.control_active_bg;
    let mut bar = div()
        .w_full()
        .px(px(6.0))
        .py(px(4.0))
        .bg(theme.pane_header_bg)
        .border_t_1()
        .border_color(theme.divider_hairline)
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(px(6.0))
        .child(with_hover_motion(
            SharedString::from(format!("sftp-{prefix}-queue-toggle-hover")),
            true,
            &motion,
            {
                let radius_sm = ct.radius_sm;
                let text_fg = theme.text;
                let comp_copy = *ct;
                let queue_title = view.msg(SftpKey::QueueTitle);
                let toggle_fn = dispatch(sink, SftpUiMsg::ToggleQueueExpanded);
                move |hover_t| {
                    div()
                        .id(SharedString::from(format!("sftp-{prefix}-queue-toggle")))
                        .flex_1()
                        .min_w(ui_rem(90.0))
                        .overflow_hidden()
                        .px(px(4.0))
                        .py(px(2.0))
                        .rounded(px(radius_sm))
                        .bg(lerp_hsla(transparent_black(), toggle_hover_bg, hover_t))
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .cursor_pointer()
                        .active(move |s| s.bg(toggle_active_bg))
                        .on_click(move |_, window, cx| toggle_fn(window, cx))
                        .child(chevron)
                        .child(
                            div()
                                .min_w_0()
                                .text_size(ui_rem(11.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(text_fg)
                                .truncate()
                                .child(queue_title),
                        )
                        .children(active_badge.map(|label| {
                            Badge::new(label, &comp_copy)
                                .tone(Tone::Accent)
                                .size(ControlSize::Xs)
                        }))
                }
            },
        ));

    let history_label = if history.is_empty() {
        view.msg(SftpKey::QueueTabHistory)
    } else {
        SharedString::from(format!(
            "{} ({})",
            view.msg(SftpKey::QueueTabHistory),
            history.len()
        ))
    };

    let mut right_controls = div()
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(4.0))
        .child(
            Chip::new(
                format!("sftp-{prefix}-tab-queue"),
                view.msg(SftpKey::QueueTabActive),
                ct,
            )
            .size(ControlSize::Xs)
            .active(!show_history)
            .motion(motion)
            .on_click(dispatch(sink, SftpUiMsg::SetQueueTabHistory(false))),
        )
        .child(
            Chip::new(format!("sftp-{prefix}-tab-history"), history_label, ct)
                .size(ControlSize::Xs)
                .icon(IconName::History)
                .active(show_history)
                .motion(motion)
                .on_click(dispatch(sink, SftpUiMsg::SetQueueTabHistory(true))),
        );

    if show_history && !history.is_empty() {
        right_controls = right_controls.child(
            Button::new(
                format!("sftp-{prefix}-history-clear"),
                view.msg(SftpKey::HistoryClear),
                ct,
            )
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Xs)
            .motion(motion)
            .on_click(dispatch(sink, SftpUiMsg::ClearTransferHistory)),
        );
    } else if !show_history && has_finished {
        right_controls = right_controls.child(
            Button::new(
                format!("sftp-{prefix}-queue-clear"),
                view.msg(SftpKey::ActionClearFinished),
                ct,
            )
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Xs)
            .motion(motion)
            .on_click(dispatch(sink, SftpUiMsg::ClearFinishedTransfers)),
        );
    }

    bar = bar.child(right_controls);

    let mut container = div().w_full().flex_shrink_0().flex().flex_col().child(bar);

    // Aggregate Total Queue Progress strip (visible whenever active or batch items exist).
    if total_prog.active_count > 0 && total_prog.total_files > 0 {
        let done_b = format_bytes(total_prog.bytes_transferred);
        let total_b = format_bytes(total_prog.total_bytes);
        let mut summary_text = view
            .fmt(SftpKey::queue_total_summary(
                total_prog.completed_files,
                total_prog.total_files,
                &done_b,
                &total_b,
            ))
            .to_string();
        if total_prog.aggregate_speed_bps > 0 {
            summary_text.push_str(" · ");
            summary_text.push_str(&format_rate(total_prog.aggregate_speed_bps));
        }
        if let Some(eta_ms) = total_prog.eta_ms {
            let eta_fmt = format_duration_ms(eta_ms);
            summary_text.push_str(" · ");
            summary_text.push_str(&view.fmt(SftpKey::queue_eta(&eta_fmt)));
        }

        container = container.child(
            div()
                .w_full()
                .px(px(10.0))
                .py(px(4.0))
                .bg(theme.control_bg)
                .border_t_1()
                .border_color(theme.divider_hairline)
                .flex()
                .flex_col()
                .gap(px(3.0))
                .child(
                    div()
                        .w_full()
                        .font_family(platform_mono_font())
                        .text_size(ui_rem(10.0))
                        .text_color(theme.text_muted)
                        .truncate()
                        .child(SharedString::from(summary_text)),
                )
                .child(
                    ProgressBar::new(
                        SharedString::from(format!("sftp-{prefix}-queue-total-prog")),
                        total_prog.fraction(),
                        ct,
                    )
                    .height(4.0)
                    .tone(Tone::Accent)
                    .motion(motion),
                ),
        );
    }

    if expanded {
        if show_history {
            container = container.child(render_transfer_history_list(
                history, active_key, connected, compact, view, sink,
            ));
        } else if transfers.is_empty() {
            let empty_box = div()
                .id(SharedString::from(format!("sftp-{prefix}-queue-scroll")))
                .w_full()
                .min_h_0()
                .max_h(px(160.0))
                .bg(theme.control_bg)
                .child(empty_notice(view.msg(SftpKey::QueueEmpty), None, view));
            container = container.child(empty_box.motion_enter(
                SharedString::from(format!("sftp-{prefix}-queue-list-enter")),
                &motion,
                TransitionPreset::Fade,
            ));
        } else {
            let transfers_rc: Rc<[TransferItem]> = Rc::from(transfers);
            let row_heights: Rc<[f32]> = transfers_rc
                .iter()
                .map(|it| if it.status.is_active() { 38.0 } else { 29.0 })
                .collect::<Vec<_>>()
                .into();
            let theme_arc = Arc::clone(view.theme);
            let i18n_clone = view.i18n.as_ref().clone();
            let sink_rc = Rc::clone(sink);

            let vlist = VirtualList::variable_item(
                SharedString::from(format!("sftp-{prefix}-queue-scroll")),
                row_heights,
                move |idx, _, _| {
                    let Some(item) = transfers_rc.get(idx) else {
                        return div().into_any_element();
                    };
                    let theme = theme_arc.as_ref();
                    let ct = &theme.components;
                    let frac = item.fraction();
                    let dir_icon = match item.direction {
                        TransferDirection::Upload => IconName::Upload,
                        TransferDirection::Download => IconName::Download,
                    };
                    let (status_color, bar_tone, detail) = match &item.status {
                        TransferStatus::Queued => (
                            theme.text_muted,
                            Tone::Neutral,
                            pawsh_ui::I18nUiExt::msg_shared(&i18n_clone, SftpKey::QueueQueued),
                        ),
                        TransferStatus::Running if item.auto_resuming => (
                            theme.warning,
                            Tone::Warning,
                            pawsh_ui::I18nUiExt::fmt_shared(
                                &i18n_clone,
                                SftpKey::queue_auto_resuming(item.retry_count, item.max_retries),
                            ),
                        ),
                        TransferStatus::Running => {
                            let mut text = format!(
                                "{} / {} · {}",
                                format_bytes(item.bytes_transferred),
                                format_bytes(item.total_bytes),
                                format_rate(item.speed_bytes_per_sec)
                            );
                            if let Some(eta_ms) = item.eta_ms() {
                                let eta_fmt = format_duration_ms(eta_ms);
                                text.push_str(" · ");
                                text.push_str(&pawsh_ui::I18nUiExt::fmt_shared(
                                    &i18n_clone,
                                    SftpKey::queue_eta(&eta_fmt),
                                ));
                            }
                            (theme.accent, Tone::Accent, SharedString::from(text))
                        }
                        TransferStatus::Completed => (
                            theme.success,
                            Tone::Success,
                            if item.resumed_from_offset > 0 {
                                let offset = format_bytes(item.resumed_from_offset);
                                SharedString::from(format!(
                                    "{} · {} ({})",
                                    pawsh_ui::I18nUiExt::msg_shared(
                                        &i18n_clone,
                                        SftpKey::QueueCompleted,
                                    ),
                                    format_bytes(item.bytes_transferred),
                                    pawsh_ui::I18nUiExt::fmt_shared(
                                        &i18n_clone,
                                        SftpKey::queue_resumed_from(&offset),
                                    ),
                                ))
                            } else {
                                SharedString::from(format!(
                                    "{} · {}",
                                    pawsh_ui::I18nUiExt::msg_shared(
                                        &i18n_clone,
                                        SftpKey::QueueCompleted,
                                    ),
                                    format_bytes(item.bytes_transferred)
                                ))
                            },
                        ),
                        TransferStatus::Skipped => (
                            theme.text_muted,
                            Tone::Neutral,
                            pawsh_ui::I18nUiExt::msg_shared(&i18n_clone, SftpKey::QueueSkipped),
                        ),
                        TransferStatus::Cancelled => (
                            theme.warning,
                            Tone::Warning,
                            pawsh_ui::I18nUiExt::msg_shared(&i18n_clone, SftpKey::QueueCancelled),
                        ),
                        TransferStatus::Failed(err) => (
                            theme.danger,
                            Tone::Danger,
                            SharedString::from(format!(
                                "{}: {err}",
                                pawsh_ui::I18nUiExt::msg_shared(&i18n_clone, SftpKey::QueueFailed)
                            )),
                        ),
                    };

                    let resume_badge = (item.was_resumed && item.status.is_active()).then(|| {
                        let offset = format_bytes(item.resumed_from_offset);
                        Badge::new(
                            pawsh_ui::I18nUiExt::fmt_shared(
                                &i18n_clone,
                                SftpKey::queue_resumed_from(&offset),
                            ),
                            ct,
                        )
                        .tone(Tone::Accent)
                        .size(ControlSize::Xs)
                    });

                    let mut row = div()
                        .w_full()
                        .h_full()
                        .px(px(10.0))
                        .py(px(5.0))
                        .border_t_1()
                        .border_color(theme.divider_hairline)
                        .flex()
                        .flex_col()
                        .justify_center()
                        .gap(px(4.0))
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(5.0))
                                        .min_w_0()
                                        .flex_1()
                                        .child(
                                            render_icon(dir_icon, 12.0, status_color)
                                                .flex_shrink_0(),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .text_size(ui_rem(11.0))
                                                .text_color(theme.text)
                                                .truncate()
                                                .child(SharedString::from(item.label.clone())),
                                        )
                                        .children(resume_badge),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.0))
                                        .flex_shrink_0()
                                        .child(
                                            div()
                                                .max_w(ui_rem(if compact { 150.0 } else { 260.0 }))
                                                .font_family(platform_mono_font())
                                                .text_size(ui_rem(10.5))
                                                .text_color(status_color)
                                                .truncate()
                                                .child(detail),
                                        )
                                        .children(item.can_resume().then(|| {
                                            IconButton::new(
                                                format!("sftp-{prefix}-resume-{}", item.id.0),
                                                IconName::Play,
                                                ct,
                                            )
                                            .box_size(18.0)
                                            .icon_size(11.0)
                                            .tooltip(pawsh_ui::I18nUiExt::msg_shared(
                                                &i18n_clone,
                                                SftpKey::TooltipResumeTransfer,
                                            ))
                                            .motion(motion)
                                            .on_click(
                                                dispatch(
                                                    &sink_rc,
                                                    SftpUiMsg::ResumeTransfer(item.id),
                                                ),
                                            )
                                        }))
                                        .children(item.status.is_active().then(|| {
                                            IconButton::new(
                                                format!("sftp-{prefix}-cancel-{}", item.id.0),
                                                IconName::Close,
                                                ct,
                                            )
                                            .box_size(18.0)
                                            .icon_size(11.0)
                                            .danger_hover(true)
                                            .tooltip(pawsh_ui::I18nUiExt::msg_shared(
                                                &i18n_clone,
                                                SftpKey::TooltipCancelTransfer,
                                            ))
                                            .motion(motion)
                                            .on_click(
                                                dispatch(
                                                    &sink_rc,
                                                    SftpUiMsg::CancelTransfer(item.id),
                                                ),
                                            )
                                        })),
                                ),
                        );

                    if item.status.is_active() {
                        row = row.child(
                            ProgressBar::new(
                                ElementId::NamedInteger(
                                    SharedString::from(format!("sftp-{prefix}-xfer-prog")),
                                    item.id.0,
                                ),
                                frac,
                                ct,
                            )
                            .height(3.0)
                            .tone(bar_tone)
                            .motion(motion),
                        );
                    }

                    row.into_any_element()
                },
            )
            .sizing_behavior(ListSizingBehavior::Infer)
            .motion(motion)
            .w_full()
            .min_h_0()
            .max_h(px(160.0))
            .bg(theme.control_bg);

            container = container.child(vlist.motion_enter(
                SharedString::from(format!("sftp-{prefix}-queue-list-enter")),
                &motion,
                TransitionPreset::Fade,
            ));
        }
    }

    container.into_any_element()
}

#[allow(
    clippy::too_many_arguments,
    reason = "sortable header cell helper receives id, label, sort column/direction, theme, click handler, and flex flag"
)]
fn sort_header_cell(
    id: String,
    label: SharedString,
    col: SortColumn,
    active_col: SortColumn,
    ascending: bool,
    theme: &ResolvedTheme,
    on_click: impl Fn(&mut gpui_kit::Window, &mut gpui_kit::App) + 'static,
    flex_grow: bool,
) -> AnyElement {
    let active = col == active_col;
    let rest_fg = if active {
        theme.accent
    } else {
        theme.text_muted
    };
    let hover_fg = if active { theme.accent } else { theme.text };
    let text = if active {
        SharedString::from(format!("{label} {}", if ascending { "▲" } else { "▼" }))
    } else {
        label
    };
    with_hover_motion_cx(SharedString::from(id), true, move |hover_t| {
        let mut el = div()
            .id("sftp-sort-body")
            .cursor_pointer()
            .text_size(ui_rem(10.5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(lerp_hsla(rest_fg, hover_fg, hover_t))
            .whitespace_nowrap()
            .overflow_hidden()
            .on_click(move |_, window, cx| on_click(window, cx))
            .child(text);

        if flex_grow {
            el = el.flex_1().min_w_0().pl(px(22.0)).truncate();
        } else {
            let w = match col {
                SortColumn::Size => COL_SIZE_WIDTH,
                SortColumn::Permissions => COL_PERMS_WIDTH,
                SortColumn::Modified => COL_MODIFIED_WIDTH,
                SortColumn::Name => 120.0,
            };
            el = el.w(px(w)).flex_shrink_0();
            if col == SortColumn::Size {
                el = el.text_right();
            }
        }
        el
    })
    .into_any_element()
}

fn empty_notice(
    text: impl Into<SharedString>,
    icon: Option<IconName>,
    view: &WorkspaceRenderView<'_>,
) -> AnyElement {
    let mut empty = EmptyState::new(text, &view.theme.components).motion(view.effective_motion());
    if let Some(ic) = icon {
        empty = empty.icon(ic);
    }
    empty.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SftpInstanceKey;
    use gpui_kit::{Context, MouseButton, MouseDownEvent, PlatformInput, Render, Window, point};
    use std::cell::Cell;
    use std::path::PathBuf;

    #[gpui_kit::test]
    fn gpui_local_parent_row_right_click_preserves_multi_selection(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        struct LocalListHarness {
            cached: SftpCachedRenderSnap,
            rclick_dispatches: Rc<Cell<usize>>,
        }

        impl Render for LocalListHarness {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
                let theme = ResolvedTheme::core_default();
                let i18n = pawsh_core::I18nRegistry::with_locale(pawsh_core::Locale::En).snapshot();
                let terminal_settings = pawsh_config::TerminalSettings::default();
                let commands = pawsh_plugin_api::CommandRegistry::new();
                let services = pawsh_plugin_api::ServiceRegistry::new();
                let motion = MotionPolicy::instant();
                let view = WorkspaceRenderView {
                    window_id: pawsh_core::WindowId::new(),
                    theme: &theme,
                    motion: &motion,
                    i18n: &i18n,
                    system_tone: pawsh_core::ThemeTone::Dark,
                    system_accent: None,
                    terminal_settings: &terminal_settings,
                    active_sessions_display: pawsh_ui::ActiveSessionsDisplay::default(),
                    chrome_layout: pawsh_ui::ChromeLayoutState::default(),
                    tabs: &[],
                    active_tab: pawsh_core::TabId::new(),
                    active_pane: None,
                    active_session: None,
                    active_cursor: None,
                    active_env_style: None,
                    all_sessions: &[],
                    zoomed_pane: None,
                    font_zoom_percent: None,
                    window_focused: true,
                    viewport_size: gpui_kit::size(px(480.0), px(300.0)),
                    active_overlay: None,
                    active_popover: None,
                    settings_open: false,
                    active_settings_tab: None,
                    active_settings_sub_section: None,
                    settings_highlight_anchor: None,
                    mcp_server_enabled: false,
                    reduce_motion: false,
                    commands: &commands,
                    quick_connect: &[],
                    plugin_descriptors: &[],
                    services: &services,
                };
                let count = Rc::clone(&self.rclick_dispatches);
                let sink = pawsh_ui::host_action_sink(move |action, _, _| {
                    if let pawsh_plugin_api::HostAction::PluginMessage { payload, .. } = action
                        && let Ok(msg) = payload.downcast::<SftpUiMsg>()
                        && matches!(*msg, SftpUiMsg::OpenLocalContextMenu { .. })
                    {
                        count.set(count.get() + 1);
                    }
                });
                div()
                    .w(px(480.0))
                    .h(px(300.0))
                    .flex()
                    .flex_col()
                    .child(render_local_file_list(&self.cached, &view, &sink))
            }
        }

        let shared = crate::SftpSharedState::with_session_registry(Arc::new(
            pawsh_ssh::SshSessionRegistry::new(),
        ));
        let mut snap = shared.ensure_instance(SftpInstanceKey::Standalone);
        snap.show_hidden = true;
        snap.local_dir = PathBuf::from("/local/work");
        snap.local_showing_drives = false;
        snap.local_entries = vec![
            LocalEntry {
                name: "..".into(),
                path: PathBuf::from("/local"),
                is_dir: true,
                size: 0,
                modified_secs: None,
            },
            LocalEntry {
                name: "one.txt".into(),
                path: PathBuf::from("/local/work/one.txt"),
                is_dir: false,
                size: 12,
                modified_secs: None,
            },
            LocalEntry {
                name: "two.txt".into(),
                path: PathBuf::from("/local/work/two.txt"),
                is_dir: false,
                size: 24,
                modified_secs: None,
            },
        ];
        snap.selected_locals
            .insert(PathBuf::from("/local/work/one.txt"));
        snap.selected_locals
            .insert(PathBuf::from("/local/work/two.txt"));

        let cached = SftpCachedRenderSnap::from_arc(Arc::new(snap));
        let rclick_dispatches = Rc::new(Cell::new(0));
        let rclick_ref = Rc::clone(&rclick_dispatches);
        let window_handle = cx.open_window(gpui_kit::size(px(480.0), px(300.0)), |_, _| {
            LocalListHarness {
                cached,
                rclick_dispatches: rclick_ref,
            }
        });
        cx.run_until_parked();
        cx.update_window(window_handle.into(), |_, window, cx| {
            window.draw(cx).clear(cx);
        })
        .unwrap();

        // Row 0 (`..`) sits directly below the column header (~y=26..58) — test row 0 (`..`) vs row 1 (`one.txt`).
        // Column header is ~26px tall, list padding is 4px, row height is 29px + 2px gap:
        // Row 0 (`..`) center is ~44px; Row 1 (`one.txt`) center is ~75px.
        cx.update_window(window_handle.into(), |_, window, cx| {
            let _ = window.dispatch_event(
                PlatformInput::MouseDown(MouseDownEvent {
                    button: MouseButton::Right,
                    position: point(px(120.0), px(44.0)),
                    modifiers: gpui_kit::Modifiers::default(),
                    click_count: 1,
                    first_mouse: false,
                }),
                cx,
            );
        })
        .unwrap();
        assert_eq!(
            rclick_dispatches.get(),
            0,
            "right-clicking local `..` must not dispatch OpenLocalContextMenu or wipe selection"
        );

        // Right-clicking row 1 (`one.txt`) MUST still dispatch OpenLocalContextMenu.
        cx.update_window(window_handle.into(), |_, window, cx| {
            let _ = window.dispatch_event(
                PlatformInput::MouseDown(MouseDownEvent {
                    button: MouseButton::Right,
                    position: point(px(120.0), px(75.0)),
                    modifiers: gpui_kit::Modifiers::default(),
                    click_count: 1,
                    first_mouse: false,
                }),
                cx,
            );
        })
        .unwrap();
        assert_eq!(
            rclick_dispatches.get(),
            1,
            "right-clicking selectable local row must dispatch OpenLocalContextMenu"
        );
    }
}
