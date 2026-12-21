//! Right-docked collapsible Command Snippets Library drawer and titlebar toggle button
//! for `pawsh.snippets`.

use crate::model::{ExecutionMode, FolderTreeRow, SnippetEntry, parent_folder_path};
use crate::search::search_snippets;
use crate::state::{
    DrawerInputFocus, LaunchSnippetRequest, SnippetsMessage, SnippetsRuntime,
    collect_broadcast_session_ids,
};
use crate::template::extract_interactive_vars;
use crate::{ICON_SNIPPETS_ASSET_PATH, PLUGIN_ID};
use gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, div, px,
};
use pawsh_core::SessionId;
use pawsh_plugin_api::HostAction;
use pawsh_ui::components::{
    Badge, Button, ButtonVariant, Card, Chip, ControlSize, Divider, DrawerContainer, DrawerDock,
    Elevation, EmptyState, IconButton, SearchInput, SectionHeader, TextInput, Tone, TooltipView,
};
use pawsh_ui::motion::{MotionPolicy, SmoothScrollExt, lerp_hsla, with_hover_motion};
use pawsh_ui::{
    HostActionSink, ICON_SM, ICON_TOOLBAR, IconName, ResolvedTheme, WorkspaceRenderView,
    render_icon, render_icon_path,
};
use std::collections::HashSet;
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
    msg: SnippetsMessage,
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

/// Renders the titlebar icon toggle button in `TitlebarSlot::Right`.
pub fn render_titlebar_toggle(
    drawer_open: bool,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let motion = view.effective_motion();
    let tip = view.t("snippets.tooltip.toggle_drawer").into_owned();
    let shortcut = if cfg!(target_os = "macos") {
        "⌘⇧S"
    } else {
        "Ctrl+Shift+S"
    };

    div()
        .flex_shrink_0()
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .child(
            IconButton::new(
                "snippets-titlebar-toggle",
                ICON_SNIPPETS_ASSET_PATH,
                &theme.components,
            )
            .variant(ButtonVariant::Ghost)
            .box_size(26.0)
            .icon_size(ICON_TOOLBAR)
            .active(drawer_open)
            .tooltip_with_shortcut(tip, shortcut)
            .motion(motion)
            .on_click(dispatch(sink, SnippetsMessage::ToggleDrawer)),
        )
        .into_any_element()
}

/// Renders the right-docked collapsible Snippets Library drawer wrapped in [`DrawerContainer`].
pub fn render_snippets_drawer(
    state: &SnippetsRuntime,
    progress: f32,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();

    let filter = state.drawer_filter();
    let filtered = search_snippets(&state.config.snippets, &filter);
    let folder_tree = state.config.build_folder_tree();
    let broadcast_targets = collect_broadcast_session_ids(view);
    let active_sid = view.active_session.map(|s| s.id);
    let active_target = view.active_session.map(|s| s.target.clone());
    let active_title = view.active_session.map(|s| s.title.clone());
    let active_cwd = view
        .active_cursor
        .and_then(|c| c.cwd.as_deref())
        .map(ToString::to_string);

    // Header bar
    let count_s = state.config.snippets.len().to_string();
    let header = div()
        .w_full()
        .px(px(12.0))
        .py(px(10.0))
        .border_b_1()
        .border_color(ct.border_subtle)
        .flex()
        .items_center()
        .justify_between()
        .gap(px(6.0))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .min_w(px(0.0))
                .child(render_icon_path(
                    ICON_SNIPPETS_ASSET_PATH,
                    ICON_TOOLBAR,
                    theme.accent,
                ))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .min_w(px(0.0))
                        .child(
                            div()
                                .text_size(px(13.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(ct.text)
                                .whitespace_nowrap()
                                .truncate()
                                .child(view.t("snippets.drawer.title").into_owned()),
                        )
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(theme.text_muted)
                                .child(
                                    view.t_args("snippets.drawer.subtitle", &[("count", &count_s)]),
                                ),
                        ),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(2.0))
                .flex_shrink_0()
                .child(
                    IconButton::new("snippets-drawer-quick-run", IconName::Zap, ct)
                        .variant(ButtonVariant::Ghost)
                        .size(ControlSize::Sm)
                        .icon_size(ICON_SM)
                        .tooltip(view.t("snippets.tooltip.quick_run").into_owned())
                        .motion(motion)
                        .on_click(dispatch(sink, SnippetsMessage::OpenQuickRun)),
                )
                .child(
                    IconButton::new("snippets-drawer-new", IconName::Plus, ct)
                        .variant(ButtonVariant::Subtle)
                        .size(ControlSize::Sm)
                        .icon_size(ICON_SM)
                        .tooltip(view.t("snippets.tooltip.new_snippet").into_owned())
                        .motion(motion)
                        .on_click(dispatch(sink, SnippetsMessage::OpenNewSnippetModal)),
                )
                .child(
                    IconButton::new("snippets-drawer-close", IconName::Close, ct)
                        .variant(ButtonVariant::Ghost)
                        .size(ControlSize::Sm)
                        .icon_size(ICON_SM)
                        .tooltip(view.t("snippets.action.close").into_owned())
                        .motion(motion)
                        .on_click(dispatch(sink, SnippetsMessage::CloseDrawer)),
                ),
        );

    // Search + Favorites row
    let search_sel_sink = Rc::clone(sink);
    let search_bar = div()
        .w_full()
        .px(px(10.0))
        .pt(px(8.0))
        .pb(px(6.0))
        .flex()
        .items_center()
        .gap(px(6.0))
        .child(
            div().flex_1().min_w(px(0.0)).child(
                SearchInput::new(
                    "snippets-drawer-search",
                    state.search_edit.text().to_string(),
                    IconName::Search,
                    ct,
                )
                .selection(
                    state.search_edit.selection_anchor(),
                    state.search_edit.cursor(),
                )
                .placeholder(view.t("snippets.drawer.search_placeholder").into_owned())
                .clear_icon(IconName::Close)
                .clear_tooltip(view.t("snippets.action.clear").into_owned())
                .focused(state.drawer_focus == Some(DrawerInputFocus::Search))
                .size(ControlSize::Sm)
                .motion(motion)
                .on_focus(dispatch(
                    sink,
                    SnippetsMessage::FocusDrawerInput(Some(DrawerInputFocus::Search)),
                ))
                .on_selection_change(move |anchor, cursor, window, cx| {
                    search_sel_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            SnippetsMessage::SetDrawerSelection {
                                focus: DrawerInputFocus::Search,
                                anchor,
                                cursor,
                            },
                        ),
                        window,
                        cx,
                    );
                })
                .on_clear(dispatch(sink, SnippetsMessage::ClearSearch)),
            ),
        )
        .child(
            Chip::new(
                "snippets-favorites-filter",
                view.t("snippets.drawer.favorites").into_owned(),
                ct,
            )
            .icon(IconName::Star)
            .active(state.favorites_only)
            .bordered(true)
            .size(ControlSize::Sm)
            .motion(motion)
            .on_click(dispatch(sink, SnippetsMessage::ToggleFavoritesFilter)),
        );

    // Folder tree section
    let folder_section = render_folder_tree_section(state, &folder_tree, view, sink);

    // Snippet items list
    let mut list = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .px(px(10.0))
        .pb(px(12.0));

    if filtered.is_empty() {
        list = list.child(
            EmptyState::new(view.t("snippets.drawer.empty_title").into_owned(), ct)
                .icon(ICON_SNIPPETS_ASSET_PATH)
                .motion(motion),
        );
    } else {
        for (idx, item) in filtered.iter().enumerate() {
            list = list.child(render_snippet_card(
                idx,
                &item.snippet,
                active_sid,
                active_target.as_ref(),
                active_title.as_deref(),
                active_cwd.as_deref(),
                &broadcast_targets,
                view,
                sink,
            ));
        }
    }

    // Optional transient status footer
    let status_footer: Option<AnyElement> = state.last_status.as_ref().map(|msg| {
        div()
            .w_full()
            .px(px(12.0))
            .py(px(6.0))
            .border_t_1()
            .border_color(ct.border_subtle)
            .bg(ct.elevated)
            .text_size(px(11.0))
            .text_color(theme.text_muted)
            .truncate()
            .child(msg.clone())
            .into_any_element()
    });

    let body = div()
        .id("snippets-drawer-scroll")
        .flex_1()
        .min_h(px(0.0))
        .w_full()
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(folder_section)
        .child(Divider::horizontal(ct))
        .child(list)
        .smooth_scroll();

    let mut inner = div()
        .size_full()
        .flex()
        .flex_col()
        .bg(theme.sidebar_bg)
        .child(header)
        .child(search_bar)
        .child(body);

    if let Some(footer) = status_footer {
        inner = inner.child(footer);
    }

    DrawerContainer::new(
        DrawerDock::Right,
        state.config.drawer_width_px,
        progress,
        ct,
    )
    .motion(motion)
    .child(inner)
    .into_any_element()
}

fn render_folder_tree_section(
    state: &SnippetsRuntime,
    tree: &[FolderTreeRow],
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();

    let mut section = div()
        .w_full()
        .px(px(10.0))
        .py(px(4.0))
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .child(SectionHeader::new(
                    view.t("snippets.drawer.folders").into_owned(),
                    ct,
                ))
                .child(
                    IconButton::new("snippets-folder-add-btn", IconName::Plus, ct)
                        .variant(ButtonVariant::Ghost)
                        .size(ControlSize::Xs)
                        .icon_size(12.0)
                        .tooltip(view.t("snippets.tooltip.add_folder").into_owned())
                        .motion(motion)
                        .on_click(dispatch(sink, SnippetsMessage::StartNewFolder)),
                ),
        );

    // Inline new-folder creation input
    if state.creating_folder {
        let sel_sink = Rc::clone(sink);
        section = section.child(
            div()
                .w_full()
                .flex()
                .items_center()
                .gap(px(4.0))
                .child(
                    div().flex_1().min_w(px(0.0)).child(
                        TextInput::new(
                            "snippets-new-folder-input",
                            state.new_folder_edit.text().to_string(),
                            ct,
                        )
                        .selection(
                            state.new_folder_edit.selection_anchor(),
                            state.new_folder_edit.cursor(),
                        )
                        .placeholder(
                            view.t("snippets.drawer.new_folder_placeholder")
                                .into_owned(),
                        )
                        .focused(state.drawer_focus == Some(DrawerInputFocus::NewFolder))
                        .size(ControlSize::Sm)
                        .motion(motion)
                        .on_focus(dispatch(
                            sink,
                            SnippetsMessage::FocusDrawerInput(Some(DrawerInputFocus::NewFolder)),
                        ))
                        .on_selection_change(
                            move |anchor, cursor, window, cx| {
                                sel_sink(
                                    HostAction::plugin_message(
                                        PLUGIN_ID,
                                        SnippetsMessage::SetDrawerSelection {
                                            focus: DrawerInputFocus::NewFolder,
                                            anchor,
                                            cursor,
                                        },
                                    ),
                                    window,
                                    cx,
                                );
                            },
                        ),
                    ),
                )
                .child(
                    IconButton::new("snippets-new-folder-ok", IconName::Check, ct)
                        .variant(ButtonVariant::Primary)
                        .size(ControlSize::Sm)
                        .icon_size(12.0)
                        .motion(motion)
                        .on_click(dispatch(sink, SnippetsMessage::SubmitNewFolder)),
                )
                .child(
                    IconButton::new("snippets-new-folder-cancel", IconName::Close, ct)
                        .variant(ButtonVariant::Ghost)
                        .size(ControlSize::Sm)
                        .icon_size(12.0)
                        .motion(motion)
                        .on_click(dispatch(sink, SnippetsMessage::CancelNewFolder)),
                ),
        );
    }

    // All / Uncategorized quick rows
    let uncategorized_count = state
        .config
        .snippets
        .iter()
        .filter(|s| s.folder.is_none())
        .count();

    section = section.child(render_root_folder_pill(
        "snippets-folder-all",
        view.t("snippets.drawer.all_snippets").into_owned(),
        state.config.snippets.len(),
        state.selected_folder.is_none(),
        theme,
        motion,
        dispatch(sink, SnippetsMessage::SelectFolder(None)),
    ));

    if uncategorized_count > 0 {
        section = section.child(render_root_folder_pill(
            "snippets-folder-uncat",
            view.t("snippets.drawer.uncategorized").into_owned(),
            uncategorized_count,
            state.selected_folder.as_deref() == Some(""),
            theme,
            motion,
            dispatch(sink, SnippetsMessage::SelectFolder(Some(String::new()))),
        ));
    }

    // Hierarchical folder rows (respecting collapsed ancestors)
    for (idx, row) in tree.iter().enumerate() {
        if has_collapsed_ancestor(&row.path, &state.collapsed_folders) {
            continue;
        }
        let is_renaming = state
            .renaming_folder
            .as_ref()
            .is_some_and(|(p, _)| p == &row.path);
        if is_renaming && let Some((_, edit)) = &state.renaming_folder {
            let sel_sink = Rc::clone(sink);
            section = section.child(
                div()
                    .w_full()
                    .pl(px((row.depth as f32) * 12.0))
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .child(
                        div().flex_1().min_w(px(0.0)).child(
                            TextInput::new(
                                SharedString::from(format!("snippets-rename-folder-{idx}")),
                                edit.text().to_string(),
                                ct,
                            )
                            .selection(edit.selection_anchor(), edit.cursor())
                            .placeholder(
                                view.t("snippets.drawer.rename_folder_placeholder")
                                    .into_owned(),
                            )
                            .focused(state.drawer_focus == Some(DrawerInputFocus::RenameFolder))
                            .size(ControlSize::Sm)
                            .motion(motion)
                            .on_focus(dispatch(
                                sink,
                                SnippetsMessage::FocusDrawerInput(Some(
                                    DrawerInputFocus::RenameFolder,
                                )),
                            ))
                            .on_selection_change(
                                move |anchor, cursor, window, cx| {
                                    sel_sink(
                                        HostAction::plugin_message(
                                            PLUGIN_ID,
                                            SnippetsMessage::SetDrawerSelection {
                                                focus: DrawerInputFocus::RenameFolder,
                                                anchor,
                                                cursor,
                                            },
                                        ),
                                        window,
                                        cx,
                                    );
                                },
                            ),
                        ),
                    )
                    .child(
                        IconButton::new("snippets-rename-ok", IconName::Check, ct)
                            .variant(ButtonVariant::Primary)
                            .size(ControlSize::Xs)
                            .icon_size(12.0)
                            .motion(motion)
                            .on_click(dispatch(sink, SnippetsMessage::SubmitRenameFolder)),
                    )
                    .child(
                        IconButton::new("snippets-rename-cancel", IconName::Close, ct)
                            .variant(ButtonVariant::Ghost)
                            .size(ControlSize::Xs)
                            .icon_size(12.0)
                            .motion(motion)
                            .on_click(dispatch(sink, SnippetsMessage::CancelRenameFolder)),
                    ),
            );
            continue;
        }

        let selected = state.selected_folder.as_deref() == Some(row.path.as_str());
        let collapsed = state.collapsed_folders.contains(&row.path);
        section = section.child(render_folder_tree_row(
            idx, row, selected, collapsed, view, sink,
        ));
    }

    section.into_any_element()
}

fn has_collapsed_ancestor(path: &str, collapsed: &HashSet<String>) -> bool {
    let mut cur = parent_folder_path(path);
    while let Some(parent) = cur {
        if collapsed.contains(&parent) {
            return true;
        }
        cur = parent_folder_path(&parent);
    }
    false
}

fn render_root_folder_pill(
    id: &'static str,
    label: String,
    count: usize,
    selected: bool,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    on_click: impl Fn(&mut gpui::Window, &mut gpui::App) + 'static,
) -> AnyElement {
    let base_bg = if selected {
        theme.accent_subtle_bg
    } else {
        gpui::transparent_black()
    };
    let hover_bg = theme.control_hover_bg;
    let fg = if selected { theme.accent } else { theme.text };
    let count_fg = theme.text_muted;

    with_hover_motion(id, true, &motion, move |hover_t| {
        div()
            .id(id)
            .w_full()
            .h(px(26.0))
            .px(px(8.0))
            .rounded(px(6.0))
            .bg(if selected {
                base_bg
            } else {
                lerp_hsla(base_bg, hover_bg, hover_t)
            })
            .flex()
            .items_center()
            .justify_between()
            .cursor_pointer()
            .on_click(move |_, window, cx| on_click(window, cx))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .min_w(px(0.0))
                    .child(render_icon(IconName::Layers, 13.0, fg))
                    .child(
                        div()
                            .text_size(px(12.0))
                            .font_weight(if selected {
                                FontWeight::MEDIUM
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(fg)
                            .truncate()
                            .child(label.clone()),
                    ),
            )
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(count_fg)
                    .child(count.to_string()),
            )
    })
    .into_any_element()
}

fn render_folder_tree_row(
    idx: usize,
    row: &FolderTreeRow,
    selected: bool,
    collapsed: bool,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();
    let base_bg = if selected {
        theme.accent_subtle_bg
    } else {
        gpui::transparent_black()
    };
    let hover_bg = theme.control_hover_bg;
    let fg = if selected { theme.accent } else { theme.text };
    let muted = theme.text_muted;
    let indent = (row.depth as f32) * 12.0;
    let select_click = dispatch(sink, SnippetsMessage::SelectFolder(Some(row.path.clone())));
    let rename_click = dispatch(sink, SnippetsMessage::StartRenameFolder(row.path.clone()));
    let delete_click = dispatch(
        sink,
        SnippetsMessage::DeleteFolder {
            path: row.path.clone(),
            delete_snippets: false,
        },
    );
    let collapse_click = dispatch(
        sink,
        SnippetsMessage::ToggleFolderCollapsed(row.path.clone()),
    );
    let has_children = row.has_children;
    let name = row.name.clone();
    let total_count = row.total_count;
    let rename_tip = view.t("snippets.tooltip.rename_folder").into_owned();
    let delete_tip = view.t("snippets.tooltip.delete_folder").into_owned();
    let comp_copy = *ct;

    with_hover_motion(
        SharedString::from(format!("snippets-folder-row-{idx}")),
        true,
        &motion,
        move |hover_t| {
            let mut left = div()
                .flex()
                .items_center()
                .gap(px(4.0))
                .flex_1()
                .min_w(px(0.0));

            if has_children {
                let chev_icon = if collapsed {
                    IconName::ChevronRight
                } else {
                    IconName::ChevronDown
                };
                left = left.child(
                    div()
                        .id(SharedString::from(format!("snippets-folder-chev-{idx}")))
                        .w(px(16.0))
                        .h(px(16.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(move |_, window, cx| {
                            cx.stop_propagation();
                            collapse_click(window, cx);
                        })
                        .child(render_icon(chev_icon, 11.0, muted)),
                );
            } else {
                left = left.child(div().w(px(16.0)));
            }

            left = left.child(render_icon(IconName::Folder, 13.0, fg)).child(
                div()
                    .text_size(px(12.0))
                    .font_weight(if selected {
                        FontWeight::MEDIUM
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(fg)
                    .truncate()
                    .child(name.clone()),
            );

            div()
                .id(SharedString::from(format!("snippets-folder-item-{idx}")))
                .w_full()
                .h(px(26.0))
                .pl(px(6.0 + indent))
                .pr(px(6.0))
                .rounded(px(6.0))
                .bg(if selected {
                    base_bg
                } else {
                    lerp_hsla(base_bg, hover_bg, hover_t)
                })
                .flex()
                .items_center()
                .justify_between()
                .gap(px(4.0))
                .cursor_pointer()
                .on_click(move |_, window, cx| select_click(window, cx))
                .child(left)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(2.0))
                        .flex_shrink_0()
                        .child(
                            div()
                                .id(SharedString::from(format!("snippets-folder-ren-{idx}")))
                                .w(px(18.0))
                                .h(px(18.0))
                                .rounded(px(4.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .tooltip(TooltipView::for_text(
                                    rename_tip.clone(),
                                    &comp_copy,
                                    motion,
                                ))
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(move |_, window, cx| {
                                    cx.stop_propagation();
                                    rename_click(window, cx);
                                })
                                .child(render_icon(IconName::Edit, 11.0, muted)),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("snippets-folder-del-{idx}")))
                                .w(px(18.0))
                                .h(px(18.0))
                                .rounded(px(4.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .tooltip(TooltipView::for_text(
                                    delete_tip.clone(),
                                    &comp_copy,
                                    motion,
                                ))
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(move |_, window, cx| {
                                    cx.stop_propagation();
                                    delete_click(window, cx);
                                })
                                .child(render_icon(IconName::Trash, 11.0, muted)),
                        )
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(muted)
                                .pl(px(2.0))
                                .child(total_count.to_string()),
                        ),
                )
        },
    )
    .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_snippet_card(
    idx: usize,
    snippet: &SnippetEntry,
    active_session: Option<SessionId>,
    active_target: Option<&pawsh_core::SessionTarget>,
    active_title: Option<&str>,
    active_cwd: Option<&str>,
    broadcast_targets: &[SessionId],
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();
    let vars = extract_interactive_vars(&snippet.command, &snippet.param_defaults);

    let make_launch = |mode: ExecutionMode| {
        dispatch(
            sink,
            SnippetsMessage::LaunchSnippet(Box::new(LaunchSnippetRequest {
                snippet_id: snippet.id.clone(),
                mode,
                active_session,
                target: active_target.cloned(),
                session_title: active_title.map(ToString::to_string),
                cwd: active_cwd.map(ToString::to_string),
                broadcast_targets: broadcast_targets.to_vec(),
            })),
        )
    };

    let mut meta_row = div().flex().items_center().flex_wrap().gap(px(4.0));
    if let Some(folder) = &snippet.folder {
        meta_row = meta_row.child(
            Badge::new(folder.clone(), ct)
                .tone(Tone::Neutral)
                .icon(IconName::Folder)
                .size(ControlSize::Xs),
        );
    }
    if !vars.is_empty() {
        let vc = vars.len().to_string();
        meta_row = meta_row.child(
            Badge::new(
                view.t_args("snippets.quick_run.vars_badge", &[("count", &vc)]),
                ct,
            )
            .tone(Tone::Accent)
            .size(ControlSize::Xs),
        );
    }
    for tag in snippet.tags.iter().take(3) {
        meta_row = meta_row.child(
            Badge::new(format!("#{tag}"), ct)
                .tone(Tone::Neutral)
                .size(ControlSize::Xs),
        );
    }

    let header_row = div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(4.0))
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .text_size(px(12.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(ct.text)
                .truncate()
                .child(snippet.title.clone()),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(2.0))
                .flex_shrink_0()
                .child(
                    IconButton::new(
                        SharedString::from(format!("snip-fav-{idx}")),
                        IconName::Star,
                        ct,
                    )
                    .variant(ButtonVariant::Ghost)
                    .size(ControlSize::Xs)
                    .icon_size(12.0)
                    .active(snippet.favorite)
                    .tooltip(view.t("snippets.tooltip.favorite").into_owned())
                    .motion(motion)
                    .on_click(dispatch(
                        sink,
                        SnippetsMessage::ToggleFavorite(snippet.id.clone()),
                    )),
                )
                .child(
                    IconButton::new(
                        SharedString::from(format!("snip-edit-{idx}")),
                        IconName::Edit,
                        ct,
                    )
                    .variant(ButtonVariant::Ghost)
                    .size(ControlSize::Xs)
                    .icon_size(12.0)
                    .tooltip(view.t("snippets.tooltip.edit").into_owned())
                    .motion(motion)
                    .on_click(dispatch(
                        sink,
                        SnippetsMessage::OpenEditSnippetModal(snippet.id.clone()),
                    )),
                )
                .child(
                    IconButton::new(
                        SharedString::from(format!("snip-del-{idx}")),
                        IconName::Trash,
                        ct,
                    )
                    .variant(ButtonVariant::Ghost)
                    .size(ControlSize::Xs)
                    .icon_size(12.0)
                    .tooltip(view.t("snippets.tooltip.delete").into_owned())
                    .motion(motion)
                    .on_click(dispatch(
                        sink,
                        SnippetsMessage::DeleteSnippet(snippet.id.clone()),
                    )),
                ),
        );

    let cmd_preview = div()
        .w_full()
        .px(px(8.0))
        .py(px(5.0))
        .rounded(px(5.0))
        .bg(ct.elevated)
        .border_1()
        .border_color(ct.border_subtle)
        .font_family(platform_mono_font())
        .text_size(px(11.0))
        .text_color(theme.text)
        .truncate()
        .child(snippet.command.clone());

    let actions_row = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(4.0))
        .child(
            Button::new(
                SharedString::from(format!("snip-insert-{idx}")),
                view.t("snippets.action.insert").into_owned(),
                ct,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Xs)
            .icon(IconName::Edit)
            .tooltip(view.t("snippets.tooltip.insert").into_owned())
            .motion(motion)
            .on_click(make_launch(ExecutionMode::Insert)),
        )
        .child(
            Button::new(
                SharedString::from(format!("snip-exec-{idx}")),
                view.t("snippets.action.execute").into_owned(),
                ct,
            )
            .variant(ButtonVariant::Primary)
            .size(ControlSize::Xs)
            .icon(IconName::Terminal)
            .tooltip(view.t("snippets.tooltip.execute").into_owned())
            .motion(motion)
            .on_click(make_launch(ExecutionMode::Execute)),
        )
        .child(
            Button::new(
                SharedString::from(format!("snip-bcast-{idx}")),
                view.t("snippets.action.broadcast").into_owned(),
                ct,
            )
            .variant(ButtonVariant::Subtle)
            .size(ControlSize::Xs)
            .icon(IconName::Zap)
            .tooltip(view.t("snippets.tooltip.broadcast").into_owned())
            .motion(motion)
            .on_click(make_launch(ExecutionMode::BroadcastExecute)),
        );

    let mut card = Card::new(ct)
        .elevation(Elevation::Flat)
        .padding(8.0)
        .motion(motion)
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(5.0))
                .child(header_row)
                .child(cmd_preview),
        );

    if !snippet.description.is_empty() {
        card = card.child(
            div()
                .text_size(px(11.0))
                .text_color(theme.text_muted)
                .truncate()
                .child(snippet.description.clone()),
        );
    }

    card.child(meta_row).child(actions_row).into_any_element()
}
