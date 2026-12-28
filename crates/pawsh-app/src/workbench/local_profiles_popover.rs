//! Floating local terminal profiles & recent workspaces popover anchored under Core's
//! titlebar `+ ▾` button (`CORE_POPOVER_LOCAL_PROFILES`).

use crate::i18n::{AppSettingsKey, WorkbenchKey};
use crate::workbench::launch_configs_modal::render_popover_launch_configs_section;
use crate::workbench::state::PopoverWorkingDirSelection;
use crate::workbench::titlebar::{
    CORE_CMD_OPEN_FOLDER, CORE_CMD_POPOVER_CWD_BROWSE, CORE_CMD_POPOVER_CWD_CURRENT,
    CORE_CMD_POPOVER_CWD_DEFAULT, CORE_CMD_POPOVER_CWD_SET_PREFIX,
    CORE_CMD_POPOVER_LAUNCH_PROFILE_PREFIX, CORE_CMD_POPOVER_PICK_FOLDER_PROFILE_PREFIX,
    CORE_CMD_POPOVER_SPLIT_PROFILE_PREFIX, CORE_CMD_WORKSPACE_OPEN_PREFIX,
    CORE_CMD_WORKSPACE_SPLIT_PREFIX, CORE_CMD_WORKSPACE_TOGGLE_PIN_PREFIX, local_profile_icon,
};
use gpui_kit::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ListSizingBehavior, MouseButton,
    ParentElement, StatefulInteractiveElement, Styled, div, px, rgba,
};
use pawsh_components::{
    BASE_UI_REM_PX, ButtonVariant, Chip, ControlSize, Divider, IconButton, Popover, TooltipView,
    VirtualList,
};
use pawsh_config::{
    RecentWorkspacesState, WorkspaceFolderEntry, normalize_workspace_folder_path,
    workspace_folder_comparison_key,
};
use pawsh_motion::{PopoverEdge, PresencePhase, lerp_hsla, with_hover_motion};
use pawsh_plugin_api::{CommandId, HostAction, LaunchConfigService};
use pawsh_term::{LocalProfileCatalog, LocalProfileKind};
use pawsh_ui::icons::{ICON_INLINE, ICON_SM, IconName, render_icon};
use pawsh_ui::theme_runtime::rgb_to_hsla;
use pawsh_ui::ui_rem;
#[cfg(target_os = "macos")]
use pawsh_ui::window_chrome::MACOS_TRAFFIC_LIGHT_INSET;
use pawsh_ui::{HostActionSink, WorkspaceRenderView};
use std::path::Path;
use std::rc::Rc;

/// Renders the floating local terminal profiles dropdown anchored under the titlebar `+ ▾` button.
///
/// Slides smoothly **downward** from the titlebar (`PopoverEdge::Top`) on enter and glides back up
/// click-through on exit via [`PresencePhase`].
#[allow(
    clippy::too_many_arguments,
    reason = "GPUI local profiles popover threads catalog, default ID, recent workspaces, working folder selection, presence, view, and sink"
)]
pub fn render_local_profiles_popover(
    catalog: &LocalProfileCatalog,
    effective_default_id: Option<&str>,
    recent_workspaces: &RecentWorkspacesState,
    popover_working_dir: &PopoverWorkingDirSelection,
    active_local_cwd: Option<&Path>,
    presence: (PresencePhase, f32),
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let (phase, progress) = presence;
    if !phase.is_mounted() {
        return div().into_any_element();
    }

    let theme = view.theme.as_ref();
    let comp = &theme.components;
    let motion = *view.motion;
    let exiting = phase.is_exiting();
    let split_enabled = view.is_plugin_active("pawsh.split_panes");
    let hover_bg = theme.control_hover_bg;
    let default_hover_bg = comp.accent_subtle_hover();
    let action_hover_bg = theme.control_active_bg;
    let split_hover_fg = theme.text;

    let refresh_sink = sink.clone();
    let close_sink = sink.clone();
    let manage_sink = sink.clone();
    let home_dir = dirs::home_dir();

    let resolved_preview_path: Option<String> = match popover_working_dir {
        PopoverWorkingDirSelection::Default => None,
        PopoverWorkingDirSelection::CurrentTab => active_local_cwd.map(|p| {
            normalize_workspace_folder_path(&p.to_string_lossy())
                .unwrap_or_else(|| p.to_string_lossy().into_owned())
        }),
        PopoverWorkingDirSelection::Custom(path) => Some(
            normalize_workspace_folder_path(&path.to_string_lossy())
                .unwrap_or_else(|| path.to_string_lossy().into_owned()),
        ),
    };
    let selected_custom_key = match popover_working_dir {
        PopoverWorkingDirSelection::Custom(path) => {
            Some(workspace_folder_comparison_key(&path.to_string_lossy()))
        }
        PopoverWorkingDirSelection::Default | PopoverWorkingDirSelection::CurrentTab => None,
    };

    let chrome = view.chrome_layout;
    let cm = view.chrome_metrics();
    let metrics = view.viewport_metrics();
    let bar_bottom = chrome.titlebar_at_bottom();
    let tb_h = if chrome.show_tab_bar {
        chrome.titlebar_height()
    } else {
        cm.titlebar_h
    };
    let popover_w_design = metrics.clamp_width_rems(352.0, 240.0, 352.0, 24.0).0 * BASE_UI_REM_PX;
    let popover_max_h_design = if metrics.has_valid_height() {
        let avail_px =
            (metrics.viewport_height_px() - metrics.scale.to_px_f32(tb_h) - 20.0).max(0.0);
        metrics.scale.to_design(avail_px).max(200.0)
    } else {
        560.0
    };
    let working_dir_overhead = if resolved_preview_path.is_some() {
        86.0
    } else {
        56.0
    };
    let launch_configs_opt = view
        .services
        .get::<std::sync::Arc<dyn LaunchConfigService>>()
        .map(|svc| svc.list_configs());
    let launch_configs_overhead = match &launch_configs_opt {
        Some(items) if !items.is_empty() => 38.0 + (items.len().min(4) as f32) * 26.0,
        Some(_) => 34.0,
        None => 0.0,
    };
    let lists_budget =
        (popover_max_h_design - 184.0 - working_dir_overhead - launch_configs_overhead).max(88.0);
    let (list_max_h, workspaces_max_h) = if recent_workspaces.is_empty() {
        ((lists_budget - 34.0).clamp(54.0, 260.0), 42.0)
    } else {
        (
            (lists_budget * 0.44).clamp(48.0, 210.0),
            (lists_budget * 0.56).clamp(56.0, 248.0),
        )
    };

    let header = div()
        .w_full()
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_between()
        .gap(ui_rem(8.0))
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .items_center()
                .gap(ui_rem(6.0))
                .child(render_icon(IconName::Terminal, ICON_SM, theme.text_muted))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .text_size(ui_rem(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text_muted)
                        .whitespace_nowrap()
                        .truncate()
                        .child(view.msg(AppSettingsKey::ProfilesPopoverTitle)),
                ),
        )
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(ui_rem(2.0))
                .child(
                    IconButton::new("profiles-popover-refresh", IconName::RefreshCw, comp)
                        .variant(ButtonVariant::Ghost)
                        .box_size(22.0)
                        .icon_size(ICON_SM)
                        .disabled(exiting)
                        .tooltip(view.msg(WorkbenchKey::TooltipRefreshProfiles))
                        .motion(motion)
                        .on_click(move |window, cx| {
                            refresh_sink(
                                HostAction::InvokeCommand(CommandId::new(
                                    "core.refresh_local_profiles",
                                )),
                                window,
                                cx,
                            );
                        }),
                )
                .child(
                    IconButton::new("profiles-popover-close", IconName::Close, comp)
                        .variant(ButtonVariant::Ghost)
                        .box_size(22.0)
                        .icon_size(ICON_SM)
                        .disabled(exiting)
                        .tooltip(view.msg(AppSettingsKey::TooltipClose))
                        .motion(motion)
                        .on_click(move |window, cx| {
                            close_sink(HostAction::ClosePopover, window, cx);
                        }),
                ),
        );

    // Working Folder selector bar — applies to any profile launched from this dropdown.
    let is_cwd_default = matches!(popover_working_dir, PopoverWorkingDirSelection::Default);
    let has_active_local_cwd = active_local_cwd.is_some();
    let is_cwd_current = matches!(popover_working_dir, PopoverWorkingDirSelection::CurrentTab)
        && has_active_local_cwd;
    let is_cwd_custom = matches!(popover_working_dir, PopoverWorkingDirSelection::Custom(_));

    let cwd_default_sink = sink.clone();
    let cwd_current_sink = sink.clone();
    let cwd_browse_sink = sink.clone();
    let current_tooltip = match active_local_cwd {
        Some(path) => {
            let display = normalize_workspace_folder_path(&path.to_string_lossy())
                .unwrap_or_else(|| path.to_string_lossy().into_owned());
            view.fmt(WorkbenchKey::working_folder_current_tooltip(
                display.as_str(),
            ))
        }
        None => view.msg(WorkbenchKey::WorkingFolderCurrentUnavailable),
    };

    let mut working_dir_section = div()
        .id("local-profiles-working-dir-bar")
        .w_full()
        .flex_shrink_0()
        .flex()
        .flex_col()
        .gap(ui_rem(5.0))
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(ui_rem(6.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(ui_rem(5.0))
                        .min_w(px(0.0))
                        .child(render_icon(IconName::Folder, 12.0, theme.text_muted))
                        .child(
                            div()
                                .text_size(ui_rem(10.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.text_muted)
                                .whitespace_nowrap()
                                .truncate()
                                .child(view.msg(WorkbenchKey::WorkingFolderLabel)),
                        ),
                ),
        )
        .child(
            div()
                .w_full()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(ui_rem(4.0))
                .child(
                    Chip::new(
                        "popover-cwd-default",
                        view.msg(WorkbenchKey::WorkingFolderDefault),
                        comp,
                    )
                    .size(ControlSize::Xs)
                    .bordered(true)
                    .active(is_cwd_default)
                    .disabled(exiting)
                    .motion(motion)
                    .on_click(move |window, cx| {
                        cwd_default_sink(
                            HostAction::InvokeCommand(CommandId::new(CORE_CMD_POPOVER_CWD_DEFAULT)),
                            window,
                            cx,
                        );
                    }),
                )
                .child(
                    Chip::new(
                        "popover-cwd-current",
                        view.msg(WorkbenchKey::WorkingFolderCurrent),
                        comp,
                    )
                    .size(ControlSize::Xs)
                    .bordered(true)
                    .active(is_cwd_current)
                    .disabled(exiting || !has_active_local_cwd)
                    .tooltip(current_tooltip)
                    .motion(motion)
                    .on_click(move |window, cx| {
                        cwd_current_sink(
                            HostAction::InvokeCommand(CommandId::new(CORE_CMD_POPOVER_CWD_CURRENT)),
                            window,
                            cx,
                        );
                    }),
                )
                .child(
                    Chip::new(
                        "popover-cwd-browse",
                        view.msg(WorkbenchKey::WorkingFolderBrowse),
                        comp,
                    )
                    .icon(IconName::FolderOpen)
                    .size(ControlSize::Xs)
                    .bordered(true)
                    .active(is_cwd_custom)
                    .disabled(exiting)
                    .motion(motion)
                    .on_click(move |window, cx| {
                        cwd_browse_sink(
                            HostAction::InvokeCommand(CommandId::new(CORE_CMD_POPOVER_CWD_BROWSE)),
                            window,
                            cx,
                        );
                    }),
                ),
        );

    if let Some(preview_path) = resolved_preview_path {
        let entry_preview = WorkspaceFolderEntry {
            path: preview_path.clone(),
            pinned: false,
            last_opened_epoch_ms: 0,
            pinned_at_epoch_ms: None,
        };
        let folder_name = entry_preview.display_name().to_string();
        let parent_hint = entry_preview.parent_display(home_dir.as_deref());
        let label_text = match parent_hint {
            Some(parent) => format!("{folder_name} · {parent}"),
            None => folder_name,
        };
        let clear_sink = sink.clone();
        working_dir_section = working_dir_section.child(
            div()
                .id("popover-cwd-preview-pill")
                .w_full()
                .px(ui_rem(7.0))
                .py(ui_rem(3.5))
                .rounded(ui_rem(6.0))
                .bg(theme.accent_subtle_bg)
                .border_1()
                .border_color(comp.accent.alpha(0.28))
                .flex()
                .items_center()
                .justify_between()
                .gap(ui_rem(6.0))
                .tooltip(TooltipView::for_text(preview_path, comp, motion))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .flex()
                        .items_center()
                        .gap(ui_rem(5.0))
                        .overflow_hidden()
                        .child(
                            render_icon(IconName::FolderOpen, 12.0, theme.accent).flex_shrink_0(),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .text_size(ui_rem(11.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.text)
                                .whitespace_nowrap()
                                .truncate()
                                .child(label_text),
                        ),
                )
                .child(
                    IconButton::new("popover-cwd-clear", IconName::Close, comp)
                        .variant(ButtonVariant::Ghost)
                        .box_size(18.0)
                        .icon_size(11.0)
                        .disabled(exiting)
                        .tooltip(view.msg(WorkbenchKey::WorkingFolderClear))
                        .motion(motion)
                        .on_click(move |window, cx| {
                            clear_sink(
                                HostAction::InvokeCommand(CommandId::new(
                                    CORE_CMD_POPOVER_CWD_DEFAULT,
                                )),
                                window,
                                cx,
                            );
                        }),
                ),
        );
    }

    let list: AnyElement = if catalog.profiles.is_empty() {
        div()
            .id("local-profiles-popover-list")
            .w_full()
            .px(ui_rem(8.0))
            .py(ui_rem(10.0))
            .text_size(ui_rem(12.0))
            .text_color(theme.text_muted)
            .child(view.msg(AppSettingsKey::ProfilesEmpty))
            .into_any_element()
    } else {
        let profiles_rc: Rc<[(String, LocalProfileKind, bool)]> = catalog
            .profiles
            .iter()
            .map(|p| {
                let is_default = effective_default_id.is_some_and(|d| d == p.id);
                (p.name.clone(), p.kind, is_default)
            })
            .collect::<Vec<_>>()
            .into();
        let profile_count = profiles_rc.len();
        let ansi_blue = rgb_to_hsla(theme.palette.ansi.blue, 1.0);
        let ansi_magenta = rgb_to_hsla(theme.palette.ansi.magenta, 1.0);
        let ansi_green = rgb_to_hsla(theme.palette.ansi.green, 1.0);
        let ansi_cyan = rgb_to_hsla(theme.palette.ansi.cyan, 1.0);
        let warning_fg = comp.warning;
        let accent_subtle_bg = theme.accent_subtle_bg;
        let text_muted = theme.text_muted;
        let text_fg = theme.text;
        let comp_copy = *comp;
        let folder_tip = view.msg(WorkbenchKey::TooltipChooseWorkingFolder);
        let split_tip = view.msg(WorkbenchKey::TooltipOpenInSplit);
        let sink_rc = sink.clone();

        VirtualList::uniform_measured_item(
            "local-profiles-popover-list",
            profile_count,
            move |idx, _, _| {
                let Some((profile_name, profile_kind, is_default)) = profiles_rc.get(idx) else {
                    return div().into_any_element();
                };
                let profile_name = profile_name.clone();
                let profile_kind = *profile_kind;
                let is_default = *is_default;
                let launch_cmd =
                    CommandId::new(format!("{CORE_CMD_POPOVER_LAUNCH_PROFILE_PREFIX}{idx}"));
                let split_cmd =
                    CommandId::new(format!("{CORE_CMD_POPOVER_SPLIT_PROFILE_PREFIX}{idx}"));
                let folder_cmd = CommandId::new(format!(
                    "{CORE_CMD_POPOVER_PICK_FOLDER_PROFILE_PREFIX}{idx}"
                ));
                let open_sink = sink_rc.clone();
                let folder_sink = sink_rc.clone();
                let split_sink = sink_rc.clone();

                let icon_color = match profile_kind {
                    LocalProfileKind::PowerShell => ansi_blue,
                    LocalProfileKind::Wsl => warning_fg,
                    LocalProfileKind::VisualStudio => ansi_magenta,
                    LocalProfileKind::Conda => ansi_green,
                    LocalProfileKind::GitBash => ansi_cyan,
                    LocalProfileKind::CommandPrompt
                    | LocalProfileKind::UnixShell
                    | LocalProfileKind::Custom => text_muted,
                };

                let shortcut_hint = (idx < 9).then(|| {
                    #[cfg(target_os = "macos")]
                    {
                        format!("⌘⌥{}", idx + 1)
                    }
                    #[cfg(not(target_os = "macos"))]
                    {
                        format!("Ctrl+Shift+{}", idx + 1)
                    }
                });

                let base_bg = if is_default {
                    accent_subtle_bg
                } else {
                    rgba(0x00000000).into()
                };
                let target_hover_bg = if is_default {
                    default_hover_bg
                } else {
                    hover_bg
                };
                let folder_tip = folder_tip.clone();
                let split_tip = split_tip.clone();

                with_hover_motion(
                    ("local-profile-item-hover", idx),
                    !exiting,
                    &motion,
                    move |row_hover_t| {
                        let cur_bg = lerp_hsla(base_bg, target_hover_bg, row_hover_t);
                        let mut item_el = div()
                            .id(("local-profile-item", idx))
                            .w_full()
                            .px(ui_rem(8.0))
                            .py(ui_rem(6.0))
                            .rounded(ui_rem(6.0))
                            .bg(cur_bg)
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(ui_rem(8.0));

                        if !exiting {
                            item_el = item_el.cursor_pointer().on_click(move |_, window, cx| {
                                open_sink(
                                    HostAction::InvokeCommand(launch_cmd.clone()),
                                    window,
                                    cx,
                                );
                            });
                        }

                        let folder_btn = with_hover_motion(
                            ("local-profile-folder-hover", idx),
                            !exiting,
                            &motion,
                            move |btn_hover_t| {
                                let fbg = lerp_hsla(
                                    rgba(0x00000000).into(),
                                    action_hover_bg,
                                    btn_hover_t,
                                );
                                let ffg = lerp_hsla(text_muted, split_hover_fg, btn_hover_t);
                                let mut btn = div()
                                    .id(("local-profile-folder", idx))
                                    .w(ui_rem(20.0))
                                    .h(ui_rem(20.0))
                                    .rounded(ui_rem(4.0))
                                    .bg(fbg)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .tooltip(TooltipView::for_text(folder_tip, &comp_copy, motion))
                                    .opacity(row_hover_t)
                                    .child(render_icon(IconName::FolderOpen, 12.0, ffg));

                                if !exiting {
                                    btn = btn
                                        .cursor_pointer()
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation();
                                        })
                                        .on_click(move |_, window, cx| {
                                            cx.stop_propagation();
                                            folder_sink(
                                                HostAction::InvokeCommand(folder_cmd.clone()),
                                                window,
                                                cx,
                                            );
                                        });
                                }
                                btn
                            },
                        );

                        let split_btn = split_enabled.then(|| {
                            with_hover_motion(
                                ("local-profile-split-hover", idx),
                                !exiting,
                                &motion,
                                move |btn_hover_t| {
                                    let sbg = lerp_hsla(
                                        rgba(0x00000000).into(),
                                        action_hover_bg,
                                        btn_hover_t,
                                    );
                                    let sfg = lerp_hsla(text_muted, split_hover_fg, btn_hover_t);
                                    let mut btn = div()
                                        .id(("local-profile-split", idx))
                                        .w(ui_rem(20.0))
                                        .h(ui_rem(20.0))
                                        .rounded(ui_rem(4.0))
                                        .bg(sbg)
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .tooltip(TooltipView::for_text(
                                            split_tip, &comp_copy, motion,
                                        ))
                                        .opacity(row_hover_t)
                                        .child(render_icon(IconName::SplitHorizontal, 12.0, sfg));

                                    if !exiting {
                                        btn = btn
                                            .cursor_pointer()
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                cx.stop_propagation();
                                            })
                                            .on_click(move |_, window, cx| {
                                                cx.stop_propagation();
                                                split_sink(
                                                    HostAction::InvokeCommand(split_cmd.clone()),
                                                    window,
                                                    cx,
                                                );
                                            });
                                    }
                                    btn
                                },
                            )
                        });

                        let mut trailing =
                            div().flex().items_center().gap(ui_rem(2.0)).flex_shrink_0();
                        if let Some(hint) = shortcut_hint {
                            trailing = trailing.child(
                                div()
                                    .pr(ui_rem(2.0))
                                    .whitespace_nowrap()
                                    .text_size(ui_rem(10.5))
                                    .text_color(text_muted)
                                    .child(hint),
                            );
                        }
                        trailing = trailing.child(folder_btn);
                        if let Some(split_el) = split_btn {
                            trailing = trailing.child(split_el);
                        }

                        item_el
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(ui_rem(8.0))
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .overflow_hidden()
                                    .child(render_icon(
                                        local_profile_icon(profile_kind),
                                        ICON_INLINE,
                                        icon_color,
                                    ))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w(px(0.0))
                                            .text_size(ui_rem(12.0))
                                            .font_weight(if is_default {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::NORMAL
                                            })
                                            .text_color(text_fg)
                                            .whitespace_nowrap()
                                            .truncate()
                                            .child(profile_name),
                                    ),
                            )
                            .child(trailing)
                    },
                )
                .into_any_element()
            },
        )
        .row_gap(ui_rem(2.0))
        .sizing_behavior(ListSizingBehavior::Infer)
        .motion(motion)
        .w_full()
        .max_h(ui_rem(list_max_h))
        .into_any_element()
    };

    let open_picker_sink = sink.clone();
    let workspaces_header = div()
        .w_full()
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_between()
        .gap(ui_rem(8.0))
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .items_center()
                .gap(ui_rem(6.0))
                .child(render_icon(IconName::Folder, ICON_SM, theme.text_muted))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .text_size(ui_rem(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text_muted)
                        .whitespace_nowrap()
                        .truncate()
                        .child(view.msg(WorkbenchKey::WorkspaceFoldersTitle)),
                ),
        )
        .child(
            IconButton::new("workspaces-popover-open-folder", IconName::FolderOpen, comp)
                .variant(ButtonVariant::Ghost)
                .box_size(22.0)
                .icon_size(ICON_SM)
                .disabled(exiting)
                .tooltip_with_shortcut(
                    view.msg(WorkbenchKey::WorkspaceFoldersOpenPicker),
                    if cfg!(target_os = "macos") {
                        "⌘⇧O"
                    } else {
                        "Ctrl+Shift+O"
                    },
                )
                .motion(motion)
                .on_click(move |window, cx| {
                    open_picker_sink(
                        HostAction::InvokeCommand(CommandId::new(CORE_CMD_OPEN_FOLDER)),
                        window,
                        cx,
                    );
                }),
        );

    let workspaces_list: AnyElement = if recent_workspaces.is_empty() {
        let empty_open_sink = sink.clone();
        let empty_hint = view.msg(WorkbenchKey::WorkspaceFoldersEmpty);
        let open_label = view.msg(WorkbenchKey::WorkspaceFoldersOpenPicker);
        let text_muted = theme.text_muted;
        let accent = theme.accent;
        div()
            .id("local-workspaces-popover-list")
            .w_full()
            .child(with_hover_motion(
                "local-workspaces-empty-hover",
                !exiting,
                &motion,
                move |hover_t| {
                    let bg = lerp_hsla(rgba(0x00000000).into(), hover_bg, hover_t);
                    let mut row = div()
                        .id("local-workspaces-empty-open")
                        .w_full()
                        .px(ui_rem(8.0))
                        .py(ui_rem(6.0))
                        .rounded(ui_rem(6.0))
                        .bg(bg)
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(ui_rem(8.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .text_size(ui_rem(11.5))
                                .text_color(text_muted)
                                .whitespace_nowrap()
                                .truncate()
                                .child(empty_hint),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_size(ui_rem(11.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(accent)
                                .whitespace_nowrap()
                                .child(open_label),
                        );
                    if !exiting {
                        row = row.cursor_pointer().on_click(move |_, window, cx| {
                            empty_open_sink(
                                HostAction::InvokeCommand(CommandId::new(CORE_CMD_OPEN_FOLDER)),
                                window,
                                cx,
                            );
                        });
                    }
                    row
                },
            ))
            .into_any_element()
    } else {
        struct WorkspaceRowData {
            path: String,
            folder_name: String,
            parent_label: Option<String>,
            is_pinned: bool,
            is_selected_cwd: bool,
        }

        let rows_rc: Rc<[WorkspaceRowData]> = recent_workspaces
            .folders
            .iter()
            .map(|entry| {
                let entry_key = workspace_folder_comparison_key(&entry.path);
                let is_selected_cwd = selected_custom_key
                    .as_deref()
                    .is_some_and(|sel| sel == entry_key);
                WorkspaceRowData {
                    path: entry.path.clone(),
                    folder_name: entry.display_name().to_string(),
                    parent_label: entry.parent_display(home_dir.as_deref()),
                    is_pinned: entry.pinned,
                    is_selected_cwd,
                }
            })
            .collect::<Vec<_>>()
            .into();
        let row_heights: Rc<[f32]> = rows_rc
            .iter()
            .map(|r| if r.parent_label.is_some() { 40.0 } else { 30.0 })
            .collect::<Vec<_>>()
            .into();

        let star_gold = comp.warning;
        let star_pinned_bg = comp.warning.alpha(0.14);
        let star_pinned_hover_bg = comp.warning.alpha(0.24);
        let text_muted = theme.text_muted;
        let text_fg = theme.text;
        let accent = theme.accent;
        let accent_subtle_bg = theme.accent_subtle_bg;
        let comp_copy = *comp;
        let tip_cwd_clear = view.msg(WorkbenchKey::WorkingFolderClear);
        let tip_cwd_use = view.msg(WorkbenchKey::WorkingFolderUseForProfiles);
        let tip_split = view.msg(WorkbenchKey::TooltipOpenInSplit);
        let tip_unpin = view.msg(WorkbenchKey::WorkspaceFoldersUnpin);
        let tip_pin = view.msg(WorkbenchKey::WorkspaceFoldersPin);
        let sink_rc = sink.clone();

        VirtualList::variable_item(
            "local-workspaces-popover-list",
            row_heights,
            move |idx, _, _| {
                let Some(entry) = rows_rc.get(idx) else {
                    return div().into_any_element();
                };
                let is_pinned = entry.is_pinned;
                let is_selected_cwd = entry.is_selected_cwd;
                let folder_name = entry.folder_name.clone();
                let parent_label = entry.parent_label.clone();
                let full_path = entry.path.clone();
                let open_cmd =
                    CommandId::new(format!("{CORE_CMD_WORKSPACE_OPEN_PREFIX}{}", entry.path));
                let split_cmd =
                    CommandId::new(format!("{CORE_CMD_WORKSPACE_SPLIT_PREFIX}{}", entry.path));
                let use_cwd_cmd = if is_selected_cwd {
                    CommandId::new(CORE_CMD_POPOVER_CWD_DEFAULT)
                } else {
                    CommandId::new(format!("{CORE_CMD_POPOVER_CWD_SET_PREFIX}{}", entry.path))
                };
                let pin_cmd = CommandId::new(format!(
                    "{CORE_CMD_WORKSPACE_TOGGLE_PIN_PREFIX}{}",
                    entry.path
                ));
                let open_sink = sink_rc.clone();
                let use_cwd_sink = sink_rc.clone();
                let split_sink = sink_rc.clone();
                let pin_sink = sink_rc.clone();
                let use_cwd_tip = if is_selected_cwd {
                    tip_cwd_clear.clone()
                } else {
                    tip_cwd_use.clone()
                };
                let split_tip = tip_split.clone();
                let pin_tip = if is_pinned {
                    tip_unpin.clone()
                } else {
                    tip_pin.clone()
                };
                let folder_icon_fg = if is_selected_cwd {
                    accent
                } else if is_pinned {
                    star_gold
                } else {
                    text_muted
                };

                with_hover_motion(
                    ("local-workspace-item-hover", idx),
                    !exiting,
                    &motion,
                    move |row_hover_t| {
                        let row_base_bg = if is_selected_cwd {
                            accent_subtle_bg
                        } else {
                            rgba(0x00000000).into()
                        };
                        let cur_bg = lerp_hsla(row_base_bg, hover_bg, row_hover_t);
                        let mut item_el = div()
                            .id(("local-workspace-item", idx))
                            .w_full()
                            .h_full()
                            .px(ui_rem(8.0))
                            .py(ui_rem(5.0))
                            .rounded(ui_rem(6.0))
                            .bg(cur_bg)
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(ui_rem(6.0));

                        if !exiting {
                            item_el = item_el.cursor_pointer().on_click(move |_, window, cx| {
                                open_sink(HostAction::InvokeCommand(open_cmd.clone()), window, cx);
                            });
                        }

                        let use_cwd_btn = with_hover_motion(
                            ("local-workspace-use-cwd-hover", idx),
                            !exiting,
                            &motion,
                            move |btn_hover_t| {
                                let ubg = if is_selected_cwd {
                                    lerp_hsla(accent_subtle_bg, action_hover_bg, btn_hover_t)
                                } else {
                                    lerp_hsla(rgba(0x00000000).into(), action_hover_bg, btn_hover_t)
                                };
                                let ufg = if is_selected_cwd {
                                    accent
                                } else {
                                    lerp_hsla(text_muted, split_hover_fg, btn_hover_t)
                                };
                                let mut btn = div()
                                    .id(("local-workspace-use-cwd", idx))
                                    .w(ui_rem(20.0))
                                    .h(ui_rem(20.0))
                                    .flex_shrink_0()
                                    .rounded(ui_rem(4.0))
                                    .bg(ubg)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .tooltip(TooltipView::for_text(use_cwd_tip, &comp_copy, motion))
                                    .opacity(if is_selected_cwd { 1.0 } else { row_hover_t })
                                    .child(render_icon(
                                        if is_selected_cwd {
                                            IconName::Check
                                        } else {
                                            IconName::CornerDownLeft
                                        },
                                        12.0,
                                        ufg,
                                    ));

                                if !exiting {
                                    btn = btn
                                        .cursor_pointer()
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation();
                                        })
                                        .on_click(move |_, window, cx| {
                                            cx.stop_propagation();
                                            use_cwd_sink(
                                                HostAction::InvokeCommand(use_cwd_cmd.clone()),
                                                window,
                                                cx,
                                            );
                                        });
                                }
                                btn
                            },
                        );

                        let split_btn = split_enabled.then(|| {
                            with_hover_motion(
                                ("local-workspace-split-hover", idx),
                                !exiting,
                                &motion,
                                move |btn_hover_t| {
                                    let sbg = lerp_hsla(
                                        rgba(0x00000000).into(),
                                        action_hover_bg,
                                        btn_hover_t,
                                    );
                                    let sfg = lerp_hsla(text_muted, split_hover_fg, btn_hover_t);
                                    let mut btn = div()
                                        .id(("local-workspace-split", idx))
                                        .w(ui_rem(20.0))
                                        .h(ui_rem(20.0))
                                        .flex_shrink_0()
                                        .rounded(ui_rem(4.0))
                                        .bg(sbg)
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .tooltip(TooltipView::for_text(
                                            split_tip, &comp_copy, motion,
                                        ))
                                        .opacity(row_hover_t)
                                        .child(render_icon(IconName::SplitHorizontal, 12.0, sfg));

                                    if !exiting {
                                        btn = btn
                                            .cursor_pointer()
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                cx.stop_propagation();
                                            })
                                            .on_click(move |_, window, cx| {
                                                cx.stop_propagation();
                                                split_sink(
                                                    HostAction::InvokeCommand(split_cmd.clone()),
                                                    window,
                                                    cx,
                                                );
                                            });
                                    }
                                    btn
                                },
                            )
                        });

                        let star_btn = with_hover_motion(
                            ("local-workspace-pin-hover", idx),
                            !exiting,
                            &motion,
                            move |btn_hover_t| {
                                let sbg = if is_pinned {
                                    lerp_hsla(star_pinned_bg, star_pinned_hover_bg, btn_hover_t)
                                } else {
                                    lerp_hsla(rgba(0x00000000).into(), action_hover_bg, btn_hover_t)
                                };
                                let sfg = if is_pinned {
                                    star_gold
                                } else {
                                    let rest = text_muted.alpha(0.55 + 0.30 * row_hover_t);
                                    lerp_hsla(rest, star_gold, btn_hover_t)
                                };
                                let mut btn = div()
                                    .id(("local-workspace-pin", idx))
                                    .w(ui_rem(20.0))
                                    .h(ui_rem(20.0))
                                    .flex_shrink_0()
                                    .rounded(ui_rem(4.0))
                                    .bg(sbg)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .tooltip(TooltipView::for_text(pin_tip, &comp_copy, motion))
                                    .child(render_icon(IconName::Star, 12.5, sfg));

                                if !exiting {
                                    btn = btn
                                        .cursor_pointer()
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation();
                                        })
                                        .on_click(move |_, window, cx| {
                                            cx.stop_propagation();
                                            pin_sink(
                                                HostAction::InvokeCommand(pin_cmd.clone()),
                                                window,
                                                cx,
                                            );
                                        });
                                }
                                btn
                            },
                        );

                        let mut text_col = div()
                            .flex_1()
                            .min_w(px(0.0))
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .w_full()
                                    .min_w(px(0.0))
                                    .text_size(ui_rem(12.0))
                                    .font_weight(if is_pinned {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::MEDIUM
                                    })
                                    .text_color(text_fg)
                                    .whitespace_nowrap()
                                    .truncate()
                                    .child(folder_name),
                            );

                        if let Some(parent) = parent_label {
                            text_col = text_col.child(
                                div()
                                    .w_full()
                                    .min_w(px(0.0))
                                    .text_size(ui_rem(10.0))
                                    .text_color(text_muted)
                                    .whitespace_nowrap()
                                    .truncate()
                                    .child(parent),
                            );
                        }

                        let mut trailing_btns =
                            div().flex().items_center().gap(ui_rem(2.0)).flex_shrink_0();
                        trailing_btns = trailing_btns.child(use_cwd_btn);
                        if let Some(split_el) = split_btn {
                            trailing_btns = trailing_btns.child(split_el);
                        }
                        trailing_btns = trailing_btns.child(star_btn);

                        item_el
                            .child(
                                div()
                                    .id(("local-workspace-label", idx))
                                    .flex()
                                    .items_center()
                                    .gap(ui_rem(8.0))
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .overflow_hidden()
                                    .tooltip(TooltipView::for_text(full_path, &comp_copy, motion))
                                    .child(
                                        render_icon(IconName::Folder, ICON_INLINE, folder_icon_fg)
                                            .flex_shrink_0(),
                                    )
                                    .child(text_col),
                            )
                            .child(trailing_btns)
                    },
                )
                .into_any_element()
            },
        )
        .row_gap(ui_rem(2.0))
        .sizing_behavior(ListSizingBehavior::Infer)
        .motion(motion)
        .w_full()
        .max_h(ui_rem(workspaces_max_h))
        .into_any_element()
    };

    let new_win_sink = sink.clone();
    let new_win_label = view.msg(WorkbenchKey::ProfilesNewWindow);
    let new_win_text = theme.text;
    let new_win_icon_fg = theme.text_muted;
    let new_win_row = with_hover_motion(
        "local-profiles-new-window-hover",
        !exiting,
        &motion,
        move |hover_t| {
            let bg = lerp_hsla(rgba(0x00000000).into(), hover_bg, hover_t);
            let mut row = div()
                .id("local-profiles-new-window")
                .w_full()
                .flex_shrink_0()
                .px(ui_rem(8.0))
                .py(ui_rem(6.0))
                .rounded(ui_rem(6.0))
                .bg(bg)
                .flex()
                .items_center()
                .justify_between()
                .gap(ui_rem(6.0))
                .text_size(ui_rem(11.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(new_win_text)
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .items_center()
                        .gap(ui_rem(6.0))
                        .min_w(px(0.0))
                        .child(render_icon(
                            IconName::AppWindow,
                            ICON_INLINE,
                            new_win_icon_fg,
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .whitespace_nowrap()
                                .truncate()
                                .child(new_win_label),
                        ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .text_size(ui_rem(10.5))
                        .text_color(new_win_icon_fg)
                        .child(if cfg!(target_os = "macos") {
                            "⌘N"
                        } else {
                            "Ctrl+Shift+N"
                        }),
                );
            if !exiting {
                row = row.cursor_pointer().on_click(move |_, window, cx| {
                    new_win_sink(HostAction::ClosePopover, window, cx);
                    new_win_sink(HostAction::OpenNewWindow, window, cx);
                });
            }
            row
        },
    );

    let manage_label = view.msg(AppSettingsKey::ProfilesManage);
    let manage_accent = theme.accent;
    let manage_row = with_hover_motion(
        "local-profiles-open-settings-hover",
        !exiting,
        &motion,
        move |hover_t| {
            let bg = lerp_hsla(rgba(0x00000000).into(), hover_bg, hover_t);
            let mut row = div()
                .id("local-profiles-open-settings")
                .w_full()
                .flex_shrink_0()
                .px(ui_rem(8.0))
                .py(ui_rem(6.0))
                .rounded(ui_rem(6.0))
                .bg(bg)
                .flex()
                .items_center()
                .gap(ui_rem(6.0))
                .text_size(ui_rem(11.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(manage_accent)
                .child(render_icon(IconName::Settings, ICON_INLINE, manage_accent))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .whitespace_nowrap()
                        .truncate()
                        .child(manage_label),
                );
            if !exiting {
                row = row.cursor_pointer().on_click(move |_, window, cx| {
                    manage_sink(HostAction::ClosePopover, window, cx);
                    manage_sink(
                        HostAction::OpenSettingsTab("terminal".to_string()),
                        window,
                        cx,
                    );
                });
            }
            row
        },
    );

    let mut popover = Popover::new("local-profiles-popover", comp)
        .edge(if bar_bottom {
            PopoverEdge::Bottom
        } else {
            PopoverEdge::Top
        })
        .width(popover_w_design)
        .max_height(popover_max_h_design)
        .padding(10.0)
        .presence(phase, progress)
        .motion(motion)
        .child(header)
        .child(working_dir_section)
        .child(Divider::horizontal(comp))
        // Wrap `ListSizingBehavior::Infer` + `max_h(...)` VirtualLists in non-scrolling flex
        // items so Taffy never inflates phantom blank height inside the Popover column.
        .child(div().w_full().min_w(ui_rem(0.0)).child(list))
        .child(Divider::horizontal(comp))
        .child(workspaces_header)
        .child(div().w_full().min_w(ui_rem(0.0)).child(workspaces_list));

    if let Some(ref launch_configs) = launch_configs_opt {
        popover =
            popover
                .child(Divider::horizontal(comp))
                .child(render_popover_launch_configs_section(
                    launch_configs,
                    exiting,
                    view,
                    sink,
                ));
    }

    let popover = popover
        .child(Divider::horizontal(comp))
        .child(new_win_row)
        .child(manage_row);

    let tab_count = if view.active_sessions_display.shows_top_tabs() || chrome.hide_sidebars {
        f32::from(u16::try_from(view.tabs.len()).unwrap_or(u16::MAX))
    } else {
        0.0
    };
    let compact_left_inset = (cfg!(target_os = "macos") && bar_bottom)
        || (!cfg!(target_os = "macos") && chrome.hide_window_controls);
    let base_left_px = if compact_left_inset {
        metrics.scale.to_px_f32(16.0)
    } else if cfg!(target_os = "macos") {
        #[cfg(target_os = "macos")]
        {
            MACOS_TRAFFIC_LIGHT_INSET + metrics.scale.to_px_f32(10.0)
        }
        #[cfg(not(target_os = "macos"))]
        {
            metrics.scale.to_px_f32(96.0)
        }
    } else {
        metrics.scale.to_px_f32(56.0)
    };
    let popover_w_px = metrics.scale.to_px_f32(popover_w_design);
    let max_left = (metrics.viewport_width_px() - popover_w_px - 12.0).max(12.0);
    let est_left = (base_left_px + tab_count * metrics.scale.to_px_f32(cm.tab_default_pitch))
        .clamp(12.0, max_left);

    let mut anchor = div().absolute().left(px(est_left));
    anchor = if bar_bottom {
        anchor.bottom(ui_rem(tb_h + 4.0))
    } else {
        anchor.top(ui_rem(tb_h + 4.0))
    };
    anchor = anchor.child(popover);

    if !exiting {
        anchor = anchor
            .occlude()
            .cursor_default()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation());
    }

    anchor.into_any_element()
}
