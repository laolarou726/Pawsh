//! Right-docked collapsible Command Snippets Library drawer and titlebar toggle button
//! for `pawsh.snippets`.

use crate::PLUGIN_ID;
use crate::i18n::SnippetsKey;
use crate::model::{ExecutionMode, FolderTreeRow, SnippetEntry, parent_folder_path};
use crate::search::search_snippets;
use crate::state::{
    DrawerInputFocus, ImportExportTab, LaunchSnippetRequest, SnippetsMessage, SnippetsRuntime,
    collect_broadcast_session_ids,
};
use crate::template::{TemplateToken, extract_interactive_vars, parse_template};
use gpui_kit::{
    AnyElement, FontWeight, HighlightStyle, InteractiveElement, IntoElement, MouseButton,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, StyledText, div, px, relative,
    transparent_black,
};
use pawsh_core::{CoreKey, SessionId};
use pawsh_plugin_api::PluginActions;
use pawsh_ui::components::{
    Badge, Button, ButtonVariant, Chip, ControlSize, Divider, DrawerContainer, DrawerDock,
    DynamicList, EmptyState, IconButton, SearchInput, SectionHeader, TextInput, Tone, TooltipView,
};
use pawsh_ui::motion::{MotionPolicy, lerp_hsla, with_hover_motion};
use pawsh_ui::ui_rem;
use pawsh_ui::{
    BASE_UI_REM_PX, HostActionSink, ICON_SM, ICON_TOOLBAR, IconName, ResolvedTheme,
    WorkspaceRenderView, render_icon,
};
use std::collections::HashSet;
use std::ops::Range;
use std::rc::Rc;

const ACTIONS: PluginActions = PluginActions::new(PLUGIN_ID);

const INLINE_DEFAULT_PREVIEW_MAX_CHARS: usize = 12;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PreviewTokenKind {
    Builtin,
    Interactive,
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

fn compact_command_preview_parts(command: &str) -> (String, Vec<(Range<usize>, PreviewTokenKind)>) {
    let parsed = parse_template(command);
    let mut plain = String::with_capacity(command.len());
    let mut highlights = Vec::new();

    for token in parsed.tokens {
        match token {
            TemplateToken::Literal(lit) => {
                let normalized = lit.replace("\r\n", " ↵ ").replace('\n', " ↵ ");
                plain.push_str(&normalized);
            }
            TemplateToken::Builtin(var) => {
                let start = plain.len();
                plain.push_str("{{");
                plain.push_str(var.canonical_name());
                plain.push_str("}}");
                let end = plain.len();
                highlights.push((start..end, PreviewTokenKind::Builtin));
            }
            TemplateToken::Interactive(spec) => {
                let start = plain.len();
                plain.push_str("{{");
                plain.push_str(&spec.name);
                if spec.is_choice() {
                    if let Some(first) = spec.choices.first()
                        && first.chars().count() <= INLINE_DEFAULT_PREVIEW_MAX_CHARS
                    {
                        plain.push(':');
                        plain.push_str(first);
                        if spec.choices.len() > 1 {
                            plain.push_str("|…");
                        }
                    }
                } else if spec.prompt.is_none()
                    && let Some(default_val) = spec.default_value.as_deref()
                    && !default_val.is_empty()
                    && default_val.chars().count() <= INLINE_DEFAULT_PREVIEW_MAX_CHARS
                {
                    plain.push(':');
                    plain.push_str(default_val);
                }
                plain.push_str("}}");
                let end = plain.len();
                highlights.push((start..end, PreviewTokenKind::Interactive));
            }
        }
    }

    (plain, highlights)
}

fn build_command_preview_text(command: &str, theme: &ResolvedTheme) -> StyledText {
    let (plain, token_ranges) = compact_command_preview_parts(command);
    let highlights = token_ranges.into_iter().map(|(range, kind)| {
        let style = match kind {
            PreviewTokenKind::Interactive => HighlightStyle {
                color: Some(theme.accent),
                font_weight: Some(FontWeight::SEMIBOLD),
                ..HighlightStyle::default()
            },
            PreviewTokenKind::Builtin => HighlightStyle {
                color: Some(theme.success),
                font_weight: Some(FontWeight::MEDIUM),
                ..HighlightStyle::default()
            },
        };
        (range, style)
    });
    StyledText::new(plain).with_highlights(highlights)
}

fn dispatch(
    sink: &HostActionSink,
    msg: SnippetsMessage,
) -> impl Fn(&mut gpui_kit::Window, &mut gpui_kit::App) + 'static {
    let sink = Rc::clone(sink);
    move |window, cx| {
        sink(ACTIONS.message(msg.clone()), window, cx);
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
    let tip = view.msg(SnippetsKey::TooltipToggleDrawer);
    let btn_box = view.chrome_metrics().titlebar_btn_box;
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
                IconName::Code,
                &theme.components,
            )
            .variant(ButtonVariant::Ghost)
            .box_size(btn_box)
            .icon_size(ICON_TOOLBAR)
            .active(drawer_open)
            .tooltip_with_shortcut(tip, shortcut)
            .motion(motion)
            .on_click(dispatch(sink, SnippetsMessage::ToggleDrawer)),
        )
        .into_any_element()
}

/// Renders the right-docked collapsible Snippets Library drawer wrapped in [`DrawerContainer`].
enum SnippetsDrawerRow {
    FoldersHeader,
    NewFolderInput,
    RootAll {
        count: usize,
    },
    RootUncategorized {
        count: usize,
    },
    RenameFolderRow {
        tree_idx: usize,
        depth: usize,
    },
    FolderRow {
        tree_idx: usize,
        selected: bool,
        collapsed: bool,
    },
    SnippetsDividerAndHeader {
        count: usize,
    },
    EmptySnippets,
    SnippetCard {
        filtered_idx: usize,
    },
}

pub fn render_snippets_drawer(
    state: &SnippetsRuntime,
    progress: f32,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();

    let drawer_w = view
        .viewport_metrics()
        .clamp_drawer_width_rems(
            state.config.drawer_width_px.clamp(240.0, 520.0),
            0.45,
            240.0,
        )
        .0
        * BASE_UI_REM_PX;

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

    // Compact single-row header bar
    let count_s = state.config.snippets.len().to_string();
    let header = div()
        .h(ui_rem(38.0))
        .w_full()
        .flex_shrink_0()
        .px(ui_rem(12.0))
        .border_b_1()
        .border_color(theme.divider_hairline)
        .flex()
        .items_center()
        .justify_between()
        .gap(px(6.0))
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .items_center()
                .gap(px(7.0))
                .child(render_icon(IconName::Code, ICON_TOOLBAR, theme.accent))
                .child(
                    div()
                        .min_w(px(0.0))
                        .text_size(ui_rem(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(ct.text)
                        .whitespace_nowrap()
                        .truncate()
                        .child(view.msg(SnippetsKey::DrawerTitle)),
                )
                .child(
                    Badge::new(count_s, ct)
                        .tone(Tone::Neutral)
                        .size(ControlSize::Xs),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(3.0))
                .flex_shrink_0()
                .child(
                    IconButton::new("snippets-drawer-io", IconName::FileCode, ct)
                        .variant(ButtonVariant::Ghost)
                        .size(ControlSize::Sm)
                        .icon_size(ICON_SM)
                        .tooltip(view.msg(SnippetsKey::TooltipImportExport))
                        .motion(motion)
                        .on_click(dispatch(
                            sink,
                            SnippetsMessage::OpenImportExport(ImportExportTab::Export),
                        )),
                )
                .child(
                    IconButton::new("snippets-drawer-quick-run", IconName::Play, ct)
                        .variant(ButtonVariant::Ghost)
                        .size(ControlSize::Sm)
                        .icon_size(ICON_SM)
                        .tooltip(view.msg(SnippetsKey::TooltipQuickRun))
                        .motion(motion)
                        .on_click(dispatch(sink, SnippetsMessage::OpenQuickRun)),
                )
                .child(
                    IconButton::new("snippets-drawer-new", IconName::Plus, ct)
                        .variant(ButtonVariant::Subtle)
                        .size(ControlSize::Sm)
                        .icon_size(ICON_SM)
                        .tooltip(view.msg(SnippetsKey::TooltipNewSnippet))
                        .motion(motion)
                        .on_click(dispatch(sink, SnippetsMessage::OpenNewSnippetModal)),
                )
                .child(
                    IconButton::new("snippets-drawer-close", IconName::Close, ct)
                        .variant(ButtonVariant::Ghost)
                        .size(ControlSize::Sm)
                        .icon_size(ICON_SM)
                        .tooltip(view.msg(CoreKey::CommonClose))
                        .motion(motion)
                        .on_click(dispatch(sink, SnippetsMessage::CloseDrawer)),
                ),
        );

    // Search + Favorites row
    let search_sel_sink = Rc::clone(sink);
    let search_bar = div()
        .w_full()
        .flex_shrink_0()
        .px(px(10.0))
        .py(px(8.0))
        .border_b_1()
        .border_color(theme.divider_hairline)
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
                .placeholder(view.msg(SnippetsKey::DrawerSearchPlaceholder))
                .clear_icon(IconName::Close)
                .clear_tooltip(view.msg(SnippetsKey::ActionClear))
                .focused(state.drawer_focus == Some(DrawerInputFocus::Search))
                .size(ControlSize::Sm)
                .motion(motion)
                .on_focus(dispatch(
                    sink,
                    SnippetsMessage::FocusDrawerInput(Some(DrawerInputFocus::Search)),
                ))
                .on_selection_change(move |anchor, cursor, window, cx| {
                    search_sel_sink(
                        ACTIONS.message(SnippetsMessage::SetDrawerSelection {
                            focus: DrawerInputFocus::Search,
                            anchor,
                            cursor,
                        }),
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
                view.msg(SnippetsKey::DrawerFavorites),
                ct,
            )
            .icon(IconName::Star)
            .active(state.favorites_only)
            .bordered(true)
            .size(ControlSize::Sm)
            .motion(motion)
            .on_click(dispatch(sink, SnippetsMessage::ToggleFavoritesFilter)),
        );

    // Flatten folder tree + divider + scope header + snippet cards into a single virtualized
    // DynamicList so off-screen folders and snippet cards skip template parsing & layout completely.
    let uncategorized_count = state
        .config
        .snippets
        .iter()
        .filter(|s| s.folder.is_none())
        .count();

    let mut drawer_rows: Vec<SnippetsDrawerRow> =
        Vec::with_capacity(folder_tree.len() + filtered.len() + 6);
    drawer_rows.push(SnippetsDrawerRow::FoldersHeader);
    if state.creating_folder {
        drawer_rows.push(SnippetsDrawerRow::NewFolderInput);
    }
    drawer_rows.push(SnippetsDrawerRow::RootAll {
        count: state.config.snippets.len(),
    });
    if uncategorized_count > 0 {
        drawer_rows.push(SnippetsDrawerRow::RootUncategorized {
            count: uncategorized_count,
        });
    }
    for (idx, row) in folder_tree.iter().enumerate() {
        if has_collapsed_ancestor(&row.path, &state.collapsed_folders) {
            continue;
        }
        let is_renaming = state
            .renaming_folder
            .as_ref()
            .is_some_and(|(p, _)| p == &row.path);
        if is_renaming {
            drawer_rows.push(SnippetsDrawerRow::RenameFolderRow {
                tree_idx: idx,
                depth: row.depth,
            });
        } else {
            drawer_rows.push(SnippetsDrawerRow::FolderRow {
                tree_idx: idx,
                selected: state.selected_folder.as_deref() == Some(row.path.as_str()),
                collapsed: state.collapsed_folders.contains(&row.path),
            });
        }
    }
    drawer_rows.push(SnippetsDrawerRow::SnippetsDividerAndHeader {
        count: filtered.len(),
    });
    if filtered.is_empty() {
        drawer_rows.push(SnippetsDrawerRow::EmptySnippets);
    } else {
        for idx in 0..filtered.len() {
            drawer_rows.push(SnippetsDrawerRow::SnippetCard { filtered_idx: idx });
        }
    }

    let list_title: SharedString = match state.selected_folder.as_deref() {
        Some("") => view.msg(SnippetsKey::DrawerUncategorized),
        Some(path) => SharedString::from(path.to_string()),
        None if state.favorites_only => view.msg(SnippetsKey::DrawerFavorites),
        None => view.msg(SnippetsKey::DrawerAllSnippets),
    };

    // Hash filter scope for reset_key so typing a query resets scroll cleanly.
    let mut reset_hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in state.search_edit.text().as_bytes() {
        reset_hash ^= u64::from(*b);
        reset_hash = reset_hash.wrapping_mul(0x0100_0000_01b3);
    }
    if let Some(ref folder) = state.selected_folder {
        reset_hash ^= 0xff;
        for b in folder.as_bytes() {
            reset_hash ^= u64::from(*b);
            reset_hash = reset_hash.wrapping_mul(0x0100_0000_01b3);
        }
    }
    reset_hash ^= u64::from(state.favorites_only);

    let layout_hash = (u64::from(state.creating_folder))
        | (u64::from(state.renaming_folder.is_some()) << 1)
        | ((state.collapsed_folders.len() as u64) << 8);

    // Optional transient status footer
    let status_footer: Option<AnyElement> = state.last_status.as_ref().map(|msg| {
        div()
            .w_full()
            .flex_shrink_0()
            .px(px(12.0))
            .py(px(6.0))
            .border_t_1()
            .border_color(theme.divider_hairline)
            .text_size(ui_rem(11.0))
            .text_color(theme.text_muted)
            .truncate()
            .child(msg.clone())
            .into_any_element()
    });

    let drawer_rows_rc = Rc::new(drawer_rows);
    let filtered_rc = Rc::new(filtered);
    let folder_tree_rc = Rc::new(folder_tree);
    let theme_arc = std::sync::Arc::clone(view.theme);
    let list_sink = Rc::clone(sink);
    let active_target_rc = Rc::new(active_target);
    let active_title_rc = Rc::new(active_title);
    let active_cwd_rc = Rc::new(active_cwd);
    let broadcast_targets_rc = Rc::new(broadcast_targets);

    let folders_title = view.msg(SnippetsKey::DrawerFolders);
    let add_folder_tip = view.msg(SnippetsKey::TooltipAddFolder);
    let new_folder_text = state.new_folder_edit.text().to_string();
    let new_folder_anchor = state.new_folder_edit.selection_anchor();
    let new_folder_cursor = state.new_folder_edit.cursor();
    let new_folder_focused = state.drawer_focus == Some(DrawerInputFocus::NewFolder);
    let new_folder_placeholder = view.msg(SnippetsKey::DrawerNewFolderPlaceholder);
    let all_snippets_label = view.msg(SnippetsKey::DrawerAllSnippets);
    let uncat_label = view.msg(SnippetsKey::DrawerUncategorized);
    let all_selected = state.selected_folder.is_none();
    let uncat_selected = state.selected_folder.as_deref() == Some("");
    let rename_edit_snap = state.renaming_folder.as_ref().map(|(_, e)| {
        (
            e.text().to_string(),
            e.selection_anchor(),
            e.cursor(),
            state.drawer_focus == Some(DrawerInputFocus::RenameFolder),
        )
    });
    let rename_placeholder = view.msg(SnippetsKey::DrawerRenameFolderPlaceholder);
    let rename_folder_tip = view.msg(SnippetsKey::TooltipRenameFolder);
    let delete_folder_tip = view.msg(SnippetsKey::TooltipDeleteFolder);
    let empty_title = view.msg(SnippetsKey::DrawerEmptyTitle);
    let card_labels = SnippetCardLabels {
        tooltip_favorite: view.msg(SnippetsKey::TooltipFavorite),
        tooltip_edit: view.msg(SnippetsKey::TooltipEdit),
        tooltip_delete: view.msg(SnippetsKey::TooltipDelete),
        action_execute: view.msg(SnippetsKey::ActionExecute),
        tooltip_execute: view.msg(SnippetsKey::TooltipExecute),
        action_insert: view.msg(SnippetsKey::ActionInsert),
        tooltip_insert: view.msg(SnippetsKey::TooltipInsert),
        action_broadcast: view.msg(SnippetsKey::ActionBroadcast),
        tooltip_broadcast: view.msg(SnippetsKey::TooltipBroadcast),
        tooltip_host_group: view.msg(SnippetsKey::TooltipHostGroup),
        vars_badge_suffix: view.fmt(SnippetsKey::quick_run_vars_badge(0)),
        locale: view.i18n.locale(),
    };

    let body = DynamicList::new(
        "snippets-drawer-scroll",
        drawer_rows_rc.len(),
        move |ix, _, _| {
            let Some(row_kind) = drawer_rows_rc.get(ix) else {
                return div().into_any_element();
            };
            let th = theme_arc.as_ref();
            let comp = &th.components;
            match row_kind {
                SnippetsDrawerRow::FoldersHeader => {
                    let add_folder_btn =
                        IconButton::new("snippets-folder-add-btn", IconName::FolderPlus, comp)
                            .variant(ButtonVariant::Ghost)
                            .size(ControlSize::Xs)
                            .icon_size(12.0)
                            .tooltip(add_folder_tip.clone())
                            .motion(motion)
                            .on_click(dispatch(&list_sink, SnippetsMessage::StartNewFolder));
                    div()
                        .w_full()
                        .px(px(12.0))
                        .pb(px(4.0))
                        .child(
                            SectionHeader::new(folders_title.clone(), comp)
                                .trailing_element(add_folder_btn),
                        )
                        .into_any_element()
                }
                SnippetsDrawerRow::NewFolderInput => {
                    let sel_sink = Rc::clone(&list_sink);
                    div()
                        .w_full()
                        .px(px(10.0))
                        .py(px(2.0))
                        .pb(px(4.0))
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .child(
                            div().flex_1().min_w(px(0.0)).child(
                                TextInput::new(
                                    "snippets-new-folder-input",
                                    new_folder_text.clone(),
                                    comp,
                                )
                                .selection(new_folder_anchor, new_folder_cursor)
                                .placeholder(new_folder_placeholder.clone())
                                .focused(new_folder_focused)
                                .size(ControlSize::Sm)
                                .motion(motion)
                                .on_focus(dispatch(
                                    &list_sink,
                                    SnippetsMessage::FocusDrawerInput(Some(
                                        DrawerInputFocus::NewFolder,
                                    )),
                                ))
                                .on_selection_change(
                                    move |anchor, cursor, window, cx| {
                                        sel_sink(
                                            ACTIONS.message(SnippetsMessage::SetDrawerSelection {
                                                focus: DrawerInputFocus::NewFolder,
                                                anchor,
                                                cursor,
                                            }),
                                            window,
                                            cx,
                                        );
                                    },
                                ),
                            ),
                        )
                        .child(
                            IconButton::new("snippets-new-folder-ok", IconName::Check, comp)
                                .variant(ButtonVariant::Primary)
                                .size(ControlSize::Sm)
                                .icon_size(12.0)
                                .motion(motion)
                                .on_click(dispatch(&list_sink, SnippetsMessage::SubmitNewFolder)),
                        )
                        .child(
                            IconButton::new("snippets-new-folder-cancel", IconName::Close, comp)
                                .variant(ButtonVariant::Ghost)
                                .size(ControlSize::Sm)
                                .icon_size(12.0)
                                .motion(motion)
                                .on_click(dispatch(&list_sink, SnippetsMessage::CancelNewFolder)),
                        )
                        .into_any_element()
                }
                SnippetsDrawerRow::RootAll { count } => div()
                    .w_full()
                    .px(px(10.0))
                    .pb(px(2.0))
                    .child(render_root_folder_pill(
                        "snippets-folder-all",
                        all_snippets_label.clone(),
                        *count,
                        all_selected,
                        th,
                        motion,
                        dispatch(&list_sink, SnippetsMessage::SelectFolder(None)),
                    ))
                    .into_any_element(),
                SnippetsDrawerRow::RootUncategorized { count } => div()
                    .w_full()
                    .px(px(10.0))
                    .pb(px(2.0))
                    .child(render_root_folder_pill(
                        "snippets-folder-uncat",
                        uncat_label.clone(),
                        *count,
                        uncat_selected,
                        th,
                        motion,
                        dispatch(
                            &list_sink,
                            SnippetsMessage::SelectFolder(Some(String::new())),
                        ),
                    ))
                    .into_any_element(),
                SnippetsDrawerRow::RenameFolderRow { tree_idx, depth } => {
                    let Some((ref text, anchor, cursor, focused)) = rename_edit_snap else {
                        return div().into_any_element();
                    };
                    let sel_sink = Rc::clone(&list_sink);
                    div()
                        .w_full()
                        .px(px(10.0))
                        .pb(px(2.0))
                        .child(
                            div()
                                .w_full()
                                .pl(px((*depth as f32) * 12.0))
                                .py(px(2.0))
                                .flex()
                                .items_center()
                                .gap(px(4.0))
                                .child(
                                    div().flex_1().min_w(px(0.0)).child(
                                        TextInput::new(
                                            ("snippets-rename-folder", *tree_idx),
                                            text.clone(),
                                            comp,
                                        )
                                        .selection(anchor, cursor)
                                        .placeholder(rename_placeholder.clone())
                                        .focused(focused)
                                        .size(ControlSize::Sm)
                                        .motion(motion)
                                        .on_focus(dispatch(
                                            &list_sink,
                                            SnippetsMessage::FocusDrawerInput(Some(
                                                DrawerInputFocus::RenameFolder,
                                            )),
                                        ))
                                        .on_selection_change(move |anchor, cursor, window, cx| {
                                            sel_sink(
                                                ACTIONS.message(
                                                    SnippetsMessage::SetDrawerSelection {
                                                        focus: DrawerInputFocus::RenameFolder,
                                                        anchor,
                                                        cursor,
                                                    },
                                                ),
                                                window,
                                                cx,
                                            );
                                        }),
                                    ),
                                )
                                .child(
                                    IconButton::new("snippets-rename-ok", IconName::Check, comp)
                                        .variant(ButtonVariant::Primary)
                                        .size(ControlSize::Xs)
                                        .icon_size(12.0)
                                        .motion(motion)
                                        .on_click(dispatch(
                                            &list_sink,
                                            SnippetsMessage::SubmitRenameFolder,
                                        )),
                                )
                                .child(
                                    IconButton::new(
                                        "snippets-rename-cancel",
                                        IconName::Close,
                                        comp,
                                    )
                                    .variant(ButtonVariant::Ghost)
                                    .size(ControlSize::Xs)
                                    .icon_size(12.0)
                                    .motion(motion)
                                    .on_click(dispatch(
                                        &list_sink,
                                        SnippetsMessage::CancelRenameFolder,
                                    )),
                                ),
                        )
                        .into_any_element()
                }
                SnippetsDrawerRow::FolderRow {
                    tree_idx,
                    selected,
                    collapsed,
                } => {
                    let Some(row) = folder_tree_rc.get(*tree_idx) else {
                        return div().into_any_element();
                    };
                    div()
                        .w_full()
                        .px(px(10.0))
                        .pb(px(2.0))
                        .child(render_folder_tree_row_owned(
                            *tree_idx,
                            row,
                            *selected,
                            *collapsed,
                            rename_folder_tip.clone(),
                            delete_folder_tip.clone(),
                            th,
                            motion,
                            &list_sink,
                        ))
                        .into_any_element()
                }
                SnippetsDrawerRow::SnippetsDividerAndHeader { count } => div()
                    .w_full()
                    .px(px(10.0))
                    .pt(px(6.0))
                    .pb(px(8.0))
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(Divider::horizontal(comp).margin(0.0))
                    .child(div().px(px(2.0)).child(
                        SectionHeader::new(list_title.clone(), comp).trailing(count.to_string()),
                    ))
                    .into_any_element(),
                SnippetsDrawerRow::EmptySnippets => div()
                    .w_full()
                    .px(px(10.0))
                    .pb(px(10.0))
                    .child(
                        EmptyState::new(empty_title.clone(), comp)
                            .icon(IconName::Code)
                            .motion(motion),
                    )
                    .into_any_element(),
                SnippetsDrawerRow::SnippetCard { filtered_idx } => {
                    let Some(item) = filtered_rc.get(*filtered_idx) else {
                        return div().into_any_element();
                    };
                    div()
                        .w_full()
                        .px(px(10.0))
                        .pb(px(8.0))
                        .child(render_snippet_card_owned(
                            *filtered_idx,
                            &item.snippet,
                            active_sid,
                            active_target_rc.as_ref().as_ref(),
                            active_title_rc.as_deref(),
                            active_cwd_rc.as_deref(),
                            &broadcast_targets_rc,
                            &card_labels,
                            th,
                            motion,
                            &list_sink,
                        ))
                        .into_any_element()
                }
            }
        },
    )
    .estimated_item_height(ui_rem(140.0))
    .reset_key(reset_hash)
    .layout_key(layout_hash)
    .flex_1()
    .min_h(px(0.0))
    .w_full()
    .py(px(8.0));

    let mut inner = div()
        .size_full()
        .flex()
        .flex_col()
        .child(header)
        .child(search_bar)
        .child(body);

    if let Some(footer) = status_footer {
        inner = inner.child(footer);
    }

    let mut drawer_theme = *ct;
    drawer_theme.surface = theme.sidebar_bg;
    DrawerContainer::new(DrawerDock::Right, drawer_w, progress, &drawer_theme)
        .motion(motion)
        .child(inner)
        .into_any_element()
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
    label: SharedString,
    count: usize,
    selected: bool,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    on_click: impl Fn(&mut gpui_kit::Window, &mut gpui_kit::App) + 'static,
) -> AnyElement {
    let base_bg = if selected {
        theme.accent_subtle_bg
    } else {
        transparent_black()
    };
    let hover_bg = theme.control_hover_bg;
    let fg = if selected { theme.accent } else { theme.text };
    let count_fg = theme.text_muted;

    with_hover_motion(id, true, &motion, move |hover_t| {
        div()
            .id(id)
            .w_full()
            .h(ui_rem(26.0))
            .px(ui_rem(8.0))
            .rounded(ui_rem(6.0))
            .bg(if selected {
                base_bg
            } else {
                lerp_hsla(base_bg, hover_bg, hover_t)
            })
            .flex()
            .items_center()
            .justify_between()
            .gap(ui_rem(6.0))
            .cursor_pointer()
            .on_click(move |_, window, cx| on_click(window, cx))
            .child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .gap(ui_rem(6.0))
                    .min_w(ui_rem(0.0))
                    .child(render_icon(IconName::Code, 13.0, fg))
                    .child(
                        div()
                            .min_w(ui_rem(0.0))
                            .text_size(ui_rem(12.0))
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
                    .flex_shrink_0()
                    .text_size(ui_rem(11.0))
                    .text_color(count_fg)
                    .child(count.to_string()),
            )
    })
    .into_any_element()
}

#[allow(
    clippy::too_many_arguments,
    reason = "folder tree row renderer takes index, row data, selection/collapse flags, tooltips, theme, motion, and action sink"
)]
fn render_folder_tree_row_owned(
    idx: usize,
    row: &FolderTreeRow,
    selected: bool,
    collapsed: bool,
    rename_tip: SharedString,
    delete_tip: SharedString,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &theme.components;
    let grp = SharedString::from(format!("snippets-folder-grp-{idx}"));
    let base_bg = if selected {
        theme.accent_subtle_bg
    } else {
        transparent_black()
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
    let comp_copy = *ct;

    let action_pill = div()
        .absolute()
        .top_0()
        .bottom_0()
        .right(px(4.0))
        .flex()
        .items_center()
        .invisible()
        .group_hover(grp.clone(), Styled::visible)
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(
            div()
                .px(px(2.0))
                .py(px(2.0))
                .rounded(px(comp_copy.radius_sm))
                .bg(comp_copy.popover_bg)
                .border_1()
                .border_color(comp_copy.border_overlay)
                .shadow(comp_copy.control_shadow())
                .flex()
                .flex_row()
                .items_center()
                .gap(px(2.0))
                .child(
                    IconButton::new(
                        SharedString::from(format!("snippets-folder-ren-{idx}")),
                        IconName::Edit,
                        &comp_copy,
                    )
                    .variant(ButtonVariant::Ghost)
                    .box_size(20.0)
                    .icon_size(11.5)
                    .radius(4.0)
                    .tooltip(rename_tip)
                    .motion(motion)
                    .on_click(move |window, cx| {
                        cx.stop_propagation();
                        rename_click(window, cx);
                    }),
                )
                .child(
                    IconButton::new(
                        SharedString::from(format!("snippets-folder-del-{idx}")),
                        IconName::Trash,
                        &comp_copy,
                    )
                    .variant(ButtonVariant::Ghost)
                    .danger_hover(true)
                    .box_size(20.0)
                    .icon_size(11.5)
                    .radius(4.0)
                    .tooltip(delete_tip)
                    .motion(motion)
                    .on_click(move |window, cx| {
                        cx.stop_propagation();
                        delete_click(window, cx);
                    }),
                ),
        );

    let row_el = with_hover_motion(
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
                        .w(ui_rem(16.0))
                        .h(ui_rem(16.0))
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
                left = left.child(div().w(ui_rem(16.0)).flex_shrink_0());
            }

            left = left.child(render_icon(IconName::Folder, 13.0, fg)).child(
                div()
                    .min_w(ui_rem(0.0))
                    .text_size(ui_rem(12.0))
                    .font_weight(if selected {
                        FontWeight::MEDIUM
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(fg)
                    .truncate()
                    .child(name),
            );

            div()
                .id(SharedString::from(format!("snippets-folder-item-{idx}")))
                .w_full()
                .h(ui_rem(26.0))
                .pl(ui_rem(6.0 + indent))
                .pr(ui_rem(8.0))
                .rounded(px(6.0))
                .bg(if selected {
                    base_bg
                } else {
                    lerp_hsla(base_bg, hover_bg, hover_t)
                })
                .flex()
                .items_center()
                .justify_between()
                .gap(px(6.0))
                .cursor_pointer()
                .on_click(move |_, window, cx| select_click(window, cx))
                .child(left)
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(ui_rem(11.0))
                        .text_color(muted)
                        .child(total_count.to_string()),
                )
        },
    );

    div()
        .group(grp)
        .relative()
        .w_full()
        .child(row_el)
        .child(action_pill)
        .into_any_element()
}

struct SnippetCardLabels {
    tooltip_favorite: SharedString,
    tooltip_edit: SharedString,
    tooltip_delete: SharedString,
    action_execute: SharedString,
    tooltip_execute: SharedString,
    action_insert: SharedString,
    tooltip_insert: SharedString,
    action_broadcast: SharedString,
    tooltip_broadcast: SharedString,
    tooltip_host_group: SharedString,
    vars_badge_suffix: SharedString,
    locale: pawsh_core::Locale,
}

impl SnippetCardLabels {
    fn vars_badge(&self, count: usize) -> SharedString {
        let _ = &self.vars_badge_suffix;
        match self.locale {
            pawsh_core::Locale::ZhCn => SharedString::from(format!("{count} 个参数")),
            _ => SharedString::from(if count == 1 {
                "1 var".to_string()
            } else {
                format!("{count} vars")
            }),
        }
    }
}

/// Renders an individual command snippet card inside the Snippets Library drawer.
#[allow(
    clippy::too_many_arguments,
    reason = "snippet card renderer takes index, snippet, active session context, broadcast targets, view, and action sink"
)]
pub fn render_snippet_card(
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
    let labels = SnippetCardLabels {
        tooltip_favorite: view.msg(SnippetsKey::TooltipFavorite),
        tooltip_edit: view.msg(SnippetsKey::TooltipEdit),
        tooltip_delete: view.msg(SnippetsKey::TooltipDelete),
        action_execute: view.msg(SnippetsKey::ActionExecute),
        tooltip_execute: view.msg(SnippetsKey::TooltipExecute),
        action_insert: view.msg(SnippetsKey::ActionInsert),
        tooltip_insert: view.msg(SnippetsKey::TooltipInsert),
        action_broadcast: view.msg(SnippetsKey::ActionBroadcast),
        tooltip_broadcast: view.msg(SnippetsKey::TooltipBroadcast),
        tooltip_host_group: view.msg(SnippetsKey::TooltipHostGroup),
        vars_badge_suffix: view.fmt(SnippetsKey::quick_run_vars_badge(0)),
        locale: view.i18n.locale(),
    };
    render_snippet_card_owned(
        idx,
        snippet,
        active_session,
        active_target,
        active_title,
        active_cwd,
        broadcast_targets,
        &labels,
        view.theme.as_ref(),
        view.effective_motion(),
        sink,
    )
}

#[allow(
    clippy::too_many_arguments,
    reason = "owned snippet card renderer takes index, snippet, session context, broadcast targets, pre-localized labels, theme, motion, and action sink"
)]
fn render_snippet_card_owned(
    idx: usize,
    snippet: &SnippetEntry,
    active_session: Option<SessionId>,
    active_target: Option<&pawsh_core::SessionTarget>,
    active_title: Option<&str>,
    active_cwd: Option<&str>,
    broadcast_targets: &[SessionId],
    labels: &SnippetCardLabels,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &theme.components;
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

    // Zone 1: Header row (Title + borderless Favorite/Edit/Delete icons) + Description
    let is_fav = snippet.favorite;
    let fav_click = dispatch(sink, SnippetsMessage::ToggleFavorite(snippet.id.clone()));
    let fav_tip = labels.tooltip_favorite.clone();
    let fav_hover_bg = ct.control_hover;
    let fav_active_bg = ct.control_active;
    let fav_rest_fg = ct.text_muted.alpha(0.65);
    let fav_color = theme.warning;
    let fav_comp = *ct;

    let fav_btn = with_hover_motion(("snip-fav-hover", idx), true, &motion, move |hover_t| {
        let icon_color = if is_fav {
            fav_color
        } else {
            lerp_hsla(fav_rest_fg, fav_color, hover_t)
        };
        div()
            .id(("snip-fav", idx))
            .w(ui_rem(22.0))
            .h(ui_rem(22.0))
            .flex_shrink_0()
            .rounded(px(5.0))
            .bg(lerp_hsla(transparent_black(), fav_hover_bg, hover_t))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .active(move |s| s.bg(fav_active_bg))
            .tooltip(TooltipView::for_text(fav_tip, &fav_comp, motion))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                fav_click(window, cx);
            })
            .child(render_icon(IconName::Star, 12.5, icon_color))
    });

    let header_row = div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(6.0))
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .text_size(ui_rem(12.5))
                .line_height(relative(1.3))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(ct.text)
                .whitespace_nowrap()
                .truncate()
                .child(snippet.title.clone()),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(2.0))
                .flex_shrink_0()
                .child(fav_btn)
                .child(
                    IconButton::new(("snip-edit", idx), IconName::Edit, ct)
                        .variant(ButtonVariant::Ghost)
                        .box_size(22.0)
                        .icon_size(12.5)
                        .radius(5.0)
                        .tooltip(labels.tooltip_edit.clone())
                        .motion(motion)
                        .on_click(dispatch(
                            sink,
                            SnippetsMessage::OpenEditSnippetModal(snippet.id.clone()),
                        )),
                )
                .child(
                    IconButton::new(("snip-del", idx), IconName::Trash, ct)
                        .variant(ButtonVariant::Ghost)
                        .danger_hover(true)
                        .box_size(22.0)
                        .icon_size(12.5)
                        .radius(5.0)
                        .tooltip(labels.tooltip_delete.clone())
                        .motion(motion)
                        .on_click(dispatch(
                            sink,
                            SnippetsMessage::DeleteSnippet(snippet.id.clone()),
                        )),
                ),
        );

    let mut header_block = div()
        .w_full()
        .min_w(px(0.0))
        .flex()
        .flex_col()
        .gap(px(3.0))
        .child(header_row);

    if !snippet.description.is_empty() {
        header_block = header_block.child(
            div()
                .w_full()
                .min_w(px(0.0))
                .text_size(ui_rem(11.0))
                .line_height(relative(1.35))
                .text_color(theme.text_muted)
                .whitespace_nowrap()
                .truncate()
                .child(snippet.description.clone()),
        );
    }

    // Zone 2: Recessed terminal command preview well with syntax-highlighted compact placeholders
    let cmd_preview = div()
        .id(("snip-cmd-preview", idx))
        .w_full()
        .min_w(px(0.0))
        .px(px(9.0))
        .py(px(6.0))
        .rounded(px(ct.radius_sm))
        .bg(if ct.is_light {
            ct.control_bg
        } else {
            theme.term_bg.alpha(0.72)
        })
        .border_1()
        .border_color(
            ct.border_subtle
                .alpha(if ct.is_light { 0.85 } else { 0.65 }),
        )
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .overflow_hidden()
        .tooltip(TooltipView::for_text(snippet.command.clone(), ct, motion))
        .child(
            div()
                .flex_shrink_0()
                .font_family(platform_mono_font())
                .text_size(ui_rem(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.accent.alpha(0.8))
                .child("$"),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .overflow_hidden()
                .whitespace_nowrap()
                .truncate()
                .font_family(platform_mono_font())
                .text_size(ui_rem(11.5))
                .line_height(relative(1.3))
                .text_color(if ct.is_light { ct.text } else { theme.term_fg })
                .child(build_command_preview_text(&snippet.command, theme)),
        );

    // Zone 3: Optional quiet inline metadata row (folder + single accent param badge + plain #tags)
    let has_meta = snippet.folder.is_some() || !vars.is_empty() || !snippet.tags.is_empty();
    let meta_row: Option<AnyElement> = has_meta.then(|| {
        let mut row = div()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap_x(px(8.0))
            .gap_y(px(4.0));

        if let Some(folder) = &snippet.folder {
            row = row.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(3.5))
                    .min_w(px(0.0))
                    .child(render_icon(IconName::Folder, 11.0, theme.text_muted))
                    .child(
                        div()
                            .max_w(ui_rem(130.0))
                            .text_size(ui_rem(10.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.text_muted)
                            .whitespace_nowrap()
                            .truncate()
                            .child(folder.clone()),
                    ),
            );
        }

        if !vars.is_empty() {
            row = row.child(
                Badge::new(labels.vars_badge(vars.len()), ct)
                    .tone(Tone::Accent)
                    .size(ControlSize::Xs),
            );
        }

        for tag in snippet.tags.iter().take(3) {
            row = row.child(
                div()
                    .text_size(ui_rem(10.5))
                    .text_color(theme.text_muted.alpha(0.82))
                    .whitespace_nowrap()
                    .child(format!("#{tag}")),
            );
        }

        if snippet.tags.len() > 3 {
            let extra = snippet.tags.len() - 3;
            row = row.child(
                div()
                    .text_size(ui_rem(10.5))
                    .text_color(theme.text_muted.alpha(0.65))
                    .whitespace_nowrap()
                    .child(format!("+{extra}")),
            );
        }

        row.into_any_element()
    });

    // Zone 4: Separated, balanced action footer
    let actions_row = div()
        .w_full()
        .pt(px(8.0))
        .border_t_1()
        .border_color(ct.border_subtle.alpha(0.65))
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(px(6.0))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(
                    Button::new(("snip-exec", idx), labels.action_execute.clone(), ct)
                        .variant(ButtonVariant::Primary)
                        .size(ControlSize::Sm)
                        .icon(IconName::Play)
                        .tooltip(labels.tooltip_execute.clone())
                        .motion(motion)
                        .on_click(make_launch(ExecutionMode::Execute)),
                )
                .child(
                    Button::new(("snip-insert", idx), labels.action_insert.clone(), ct)
                        .variant(ButtonVariant::Secondary)
                        .size(ControlSize::Sm)
                        .icon(IconName::CornerDownLeft)
                        .tooltip(labels.tooltip_insert.clone())
                        .motion(motion)
                        .on_click(make_launch(ExecutionMode::Insert)),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(2.0))
                .child(
                    Button::new(("snip-bcast", idx), labels.action_broadcast.clone(), ct)
                        .variant(ButtonVariant::Ghost)
                        .size(ControlSize::Sm)
                        .icon(IconName::Radio)
                        .tooltip(labels.tooltip_broadcast.clone())
                        .motion(motion)
                        .on_click(make_launch(ExecutionMode::BroadcastExecute)),
                )
                .child(
                    IconButton::new(("snip-group-run", idx), IconName::Server, ct)
                        .variant(ButtonVariant::Ghost)
                        .box_size(24.0)
                        .icon_size(12.5)
                        .radius(5.0)
                        .tooltip(labels.tooltip_host_group.clone())
                        .motion(motion)
                        .on_click(make_launch(ExecutionMode::HostGroup)),
                ),
        );

    let rest_bg = if ct.is_light {
        ct.elevated
    } else {
        ct.control_bg
    };
    let hover_bg = if ct.is_light {
        ct.elevated
    } else {
        lerp_hsla(ct.control_bg, ct.control_hover, 0.70)
    };
    let rest_border = ct.border_subtle;
    let hover_border = ct.border_overlay;
    let radius = ct.radius_md;
    let is_light = ct.is_light;
    let light_shadow = is_light.then(|| ct.control_shadow());

    with_hover_motion(("snip-card-hover", idx), true, &motion, move |hover_t| {
        let mut card = div()
            .id(("snip-card", idx))
            .w_full()
            .min_w(px(0.0))
            .px(px(11.0))
            .py(px(10.0))
            .rounded(px(radius))
            .bg(lerp_hsla(rest_bg, hover_bg, hover_t))
            .border_1()
            .border_color(lerp_hsla(rest_border, hover_border, hover_t))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(header_block)
            .child(cmd_preview);

        if let Some(shadow) = light_shadow {
            card = card.shadow(shadow);
        }

        if let Some(meta) = meta_row {
            card = card.child(meta);
        }

        card.child(actions_row)
    })
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_preview_simplifies_prompted_and_long_default_placeholders() {
        let cmd = "kubectl get pods -n {{namespace|Kubernetes namespace|default}} --label {{selector:app=very-long-label-name}}";
        let (plain, highlights) = compact_command_preview_parts(cmd);
        assert_eq!(
            plain,
            "kubectl get pods -n {{namespace}} --label {{selector}}"
        );
        assert_eq!(highlights.len(), 2);
        assert_eq!(&plain[highlights[0].0.clone()], "{{namespace}}");
        assert_eq!(highlights[0].1, PreviewTokenKind::Interactive);
        assert_eq!(&plain[highlights[1].0.clone()], "{{selector}}");
        assert_eq!(highlights[1].1, PreviewTokenKind::Interactive);
    }

    #[test]
    fn compact_preview_preserves_short_inline_defaults() {
        let cmd = "docker logs -f --tail {{lines:100}} {{container|Container name|app}}";
        let (plain, highlights) = compact_command_preview_parts(cmd);
        assert_eq!(plain, "docker logs -f --tail {{lines:100}} {{container}}");
        assert_eq!(highlights.len(), 2);
        assert_eq!(&plain[highlights[0].0.clone()], "{{lines:100}}");
        assert_eq!(highlights[0].1, PreviewTokenKind::Interactive);
        assert_eq!(&plain[highlights[1].0.clone()], "{{container}}");
        assert_eq!(highlights[1].1, PreviewTokenKind::Interactive);
    }

    #[test]
    fn compact_preview_highlights_builtins_collapses_newlines_and_keeps_escapes() {
        let cmd = "echo \"[{{DATE}}] {{user}}@{{host}}\"\r\nprintf '\\{{literal}}\\n'";
        let (plain, highlights) = compact_command_preview_parts(cmd);
        assert_eq!(
            plain,
            "echo \"[{{date}}] {{user}}@{{host}}\" ↵ printf '{{literal}}\\n'"
        );
        assert_eq!(highlights.len(), 3);
        assert_eq!(&plain[highlights[0].0.clone()], "{{date}}");
        assert_eq!(highlights[0].1, PreviewTokenKind::Builtin);
        assert_eq!(&plain[highlights[1].0.clone()], "{{user}}");
        assert_eq!(highlights[1].1, PreviewTokenKind::Builtin);
        assert_eq!(&plain[highlights[2].0.clone()], "{{host}}");
        assert_eq!(highlights[2].1, PreviewTokenKind::Builtin);
    }
}
