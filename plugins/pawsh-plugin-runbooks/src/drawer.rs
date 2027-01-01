//! Right-docked collapsible Interactive Runbooks Drawer and titlebar toggle button for
//! `pawsh.runbooks`.
//!
//! Respects `DensityMetrics`, `ui_rem`, 1.0x/1.5x scaling, Comfortable/Compact density, all 4
//! High-Contrast themes, non-blocking OS file pickers (`cx.prompt_for_paths` /
//! `cx.prompt_for_new_path` + `cx.background_executor()`), and routes every step **Run** action
//! strictly through Pawsh's command guard (`HostAction::ExecuteGuardedCommand`).

use crate::PLUGIN_ID;
use crate::i18n::RunbooksKey;
use crate::model::{
    DEFAULT_DRAWER_WIDTH_PX, MAX_DRAWER_WIDTH_PX, MIN_DRAWER_WIDTH_PX, Runbook,
    RunbookImportConflictPolicy, RunbookParam, RunbookStep, StepRunStatus,
};
use crate::state::{
    BannerTone, DrawerInputFocus, RunbooksMessage, RunbooksRuntime, StepActionRequest,
};
use crate::store::{export_markdown_file, import_markdown_file, import_warp_yaml_file};
use gpui_kit::{
    AnyElement, App, FontWeight, InteractiveElement, IntoElement, ListSizingBehavior, MouseButton,
    ParentElement, PathPromptOptions, SharedString, StatefulInteractiveElement, Styled, Window,
    div, relative, transparent_black,
};
use pawsh_core::{CoreKey, SessionId, SessionTarget, TemplateContext};
use pawsh_plugin_api::PluginActions;
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, Card, Chip, ControlSize, Divider, DrawerContainer,
    DrawerDock, EmptyState, IconButton, SearchInput, SectionHeader, SegmentedControl,
    SegmentedItem, TextInput, Tone, VirtualList,
};
use pawsh_ui::motion::{SmoothScrollExt, lerp_hsla, with_hover_motion};
use pawsh_ui::ui_rem;
use pawsh_ui::{
    BASE_UI_REM_PX, HostActionSink, ICON_SM, ICON_TOOLBAR, IconName, WorkspaceRenderView,
    render_icon,
};
use std::path::PathBuf;
use std::rc::Rc;

const ACTIONS: PluginActions = PluginActions::new(PLUGIN_ID);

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
    msg: RunbooksMessage,
) -> impl Fn(&mut Window, &mut App) + 'static {
    let sink = Rc::clone(sink);
    move |window, cx| {
        sink(ACTIONS.message(msg.clone()), window, cx);
    }
}

/// Launches a non-blocking native file picker and imports Markdown `.md` or Warp `.yaml` files
/// off the UI thread via `cx.background_executor()`.
pub(crate) fn launch_native_import_picker(
    is_warp_yaml: bool,
    prompt_title: SharedString,
    window: &mut Window,
    cx: &mut App,
    sink: HostActionSink,
) {
    let rx = cx.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: true,
        prompt: Some(prompt_title),
    });
    let win_handle = window.window_handle();
    cx.spawn(async move |cx| {
        let paths = match rx.await {
            Ok(Ok(Some(paths))) if !paths.is_empty() => paths,
            Ok(Ok(_)) | Err(_) => return,
            Ok(Err(err)) => {
                let msg = RunbooksMessage::ReportImportError(err.to_string());
                let _ = win_handle.update(cx, |_, window, cx| {
                    sink(ACTIONS.message(msg), window, cx);
                    window.activate_window();
                });
                return;
            }
        };
        let result = cx
            .background_executor()
            .spawn(async move {
                let mut imported = Vec::new();
                for path in paths {
                    if is_warp_yaml {
                        let mut docs = import_warp_yaml_file(&path).map_err(|e| e.to_string())?;
                        imported.append(&mut docs);
                    } else {
                        let rb = import_markdown_file(&path).map_err(|e| e.to_string())?;
                        imported.push(rb);
                    }
                }
                Ok::<Vec<Runbook>, String>(imported)
            })
            .await;

        let msg = match result {
            Ok(runbooks) => RunbooksMessage::ApplyImportedRunbooks { runbooks },
            Err(detail) => RunbooksMessage::ReportImportError(detail),
        };
        let _ = win_handle.update(cx, |_, window, cx| {
            sink(ACTIONS.message(msg), window, cx);
            window.activate_window();
        });
    })
    .detach();
}

/// Launches a non-blocking native Save dialog and exports `runbook` as native Markdown `.md`
/// off the UI thread via `cx.background_executor()`.
pub(crate) fn launch_native_export_picker(
    runbook: Runbook,
    window: &mut Window,
    cx: &mut App,
    sink: HostActionSink,
) {
    let suggested = suggest_markdown_filename(&runbook.name);
    let initial_dir = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
    let rx = cx.prompt_for_new_path(&initial_dir, Some(&suggested));
    let win_handle = window.window_handle();
    cx.spawn(async move |cx| {
        let path = match rx.await {
            Ok(Ok(Some(path))) => path,
            Ok(Ok(None)) | Err(_) => return,
            Ok(Err(err)) => {
                let msg = RunbooksMessage::ReportExportError(err.to_string());
                let _ = win_handle.update(cx, |_, window, cx| {
                    sink(ACTIONS.message(msg), window, cx);
                    window.activate_window();
                });
                return;
            }
        };
        let result = cx
            .background_executor()
            .spawn(async move {
                export_markdown_file(&path, &runbook).map_err(|e| e.to_string())?;
                Ok::<String, String>(path.to_string_lossy().into_owned())
            })
            .await;

        let msg = match result {
            Ok(saved_path) => RunbooksMessage::ReportExportSuccess(saved_path),
            Err(detail) => RunbooksMessage::ReportExportError(detail),
        };
        let _ = win_handle.update(cx, |_, window, cx| {
            sink(ACTIONS.message(msg), window, cx);
            window.activate_window();
        });
    })
    .detach();
}

fn suggest_markdown_filename(name: &str) -> String {
    let mut slug = String::new();
    let mut last_dash = false;
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash && !slug.is_empty() {
            slug.push('-');
            last_dash = true;
        }
    }
    let clean = slug.trim_matches('-');
    if clean.is_empty() {
        "runbook.md".to_string()
    } else {
        format!("{clean}.md")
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
    let tip = view.msg(RunbooksKey::TooltipToggleDrawer);
    let btn_box = view.chrome_metrics().titlebar_btn_box;
    let shortcut = if cfg!(target_os = "macos") {
        "⌘⌥J"
    } else {
        "Ctrl+Alt+J"
    };

    div()
        .flex_shrink_0()
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .child(
            IconButton::new(
                "runbooks-titlebar-toggle",
                IconName::FileText,
                &theme.components,
            )
            .variant(ButtonVariant::Ghost)
            .box_size(btn_box)
            .icon_size(ICON_TOOLBAR)
            .active(drawer_open)
            .tooltip_with_shortcut(tip, shortcut)
            .motion(motion)
            .on_click(dispatch(sink, RunbooksMessage::ToggleDrawer)),
        )
        .into_any_element()
}

/// Renders the right-docked collapsible Interactive Runbooks Drawer wrapped in [`DrawerContainer`].
pub fn render_runbooks_drawer(
    state: &RunbooksRuntime,
    progress: f32,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let density = view.density();
    let motion = view.effective_motion();

    let preferred_w = state
        .config
        .drawer_width_px
        .clamp(MIN_DRAWER_WIDTH_PX, MAX_DRAWER_WIDTH_PX)
        .max(DEFAULT_DRAWER_WIDTH_PX.min(state.config.drawer_width_px));
    let drawer_w = view
        .viewport_metrics()
        .clamp_drawer_width_rems(preferred_w, 0.48, MIN_DRAWER_WIDTH_PX)
        .0
        * BASE_UI_REM_PX;

    let active_sid = view.active_session.map(|s| s.id);
    let active_target = view.active_session.map(|s| s.target.clone());
    let active_title = view.active_session.map(|s| s.title.clone());
    let active_cwd = view
        .active_cursor
        .and_then(|c| c.cwd.as_deref())
        .map(ToString::to_string);
    let template_ctx = TemplateContext::resolve_now(
        active_target.as_ref(),
        active_title.as_deref(),
        active_cwd.as_deref(),
    );

    let pad_x = density.row_pad_x;
    let gap = density.form_field_gap;

    // 1. Header bar with import/export/new/close actions
    let import_md_title = view.msg(RunbooksKey::PickerImportMdTitle);
    let import_md_sink = Rc::clone(sink);
    let import_warp_title = view.msg(RunbooksKey::PickerImportWarpTitle);
    let import_warp_sink = Rc::clone(sink);
    let export_rb = state.selected_runbook().cloned();
    let export_sink = Rc::clone(sink);

    let header = div()
        .min_h(ui_rem(38.0))
        .w_full()
        .flex_shrink_0()
        .px(ui_rem(pad_x))
        .py(ui_rem(4.0))
        .border_b_1()
        .border_color(theme.divider_hairline)
        .flex()
        .items_center()
        .justify_between()
        .gap(ui_rem(6.0))
        .child(
            div()
                .flex_1()
                .min_w(ui_rem(0.0))
                .flex()
                .items_center()
                .gap(ui_rem(6.0))
                .child(render_icon(IconName::FileText, ICON_TOOLBAR, theme.accent))
                .child(
                    div()
                        .min_w(ui_rem(0.0))
                        .text_size(ui_rem(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(ct.text)
                        .whitespace_nowrap()
                        .truncate()
                        .child(view.msg(RunbooksKey::DrawerTitle)),
                )
                .child(
                    div()
                        .text_size(ui_rem(11.0))
                        .text_color(theme.text_muted)
                        .child(state.runbooks.len().to_string()),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(ui_rem(2.0))
                .flex_shrink_0()
                .child(
                    IconButton::new("runbooks-drawer-import-md", IconName::FileInput, ct)
                        .variant(ButtonVariant::Ghost)
                        .size(ControlSize::Sm)
                        .icon_size(ICON_SM)
                        .tooltip(view.msg(RunbooksKey::TooltipImportMd))
                        .motion(motion)
                        .on_click(move |window, cx| {
                            launch_native_import_picker(
                                false,
                                import_md_title.clone(),
                                window,
                                cx,
                                Rc::clone(&import_md_sink),
                            );
                        }),
                )
                .child(
                    IconButton::new("runbooks-drawer-import-warp", IconName::Download, ct)
                        .variant(ButtonVariant::Ghost)
                        .size(ControlSize::Sm)
                        .icon_size(ICON_SM)
                        .tooltip(view.msg(RunbooksKey::TooltipImportWarp))
                        .motion(motion)
                        .on_click(move |window, cx| {
                            launch_native_import_picker(
                                true,
                                import_warp_title.clone(),
                                window,
                                cx,
                                Rc::clone(&import_warp_sink),
                            );
                        }),
                )
                .child(
                    IconButton::new("runbooks-drawer-export-md", IconName::FileOutput, ct)
                        .variant(ButtonVariant::Ghost)
                        .size(ControlSize::Sm)
                        .icon_size(ICON_SM)
                        .disabled(export_rb.is_none())
                        .tooltip(view.msg(RunbooksKey::TooltipExportMd))
                        .motion(motion)
                        .on_click(move |window, cx| {
                            if let Some(rb) = export_rb.clone() {
                                launch_native_export_picker(
                                    rb,
                                    window,
                                    cx,
                                    Rc::clone(&export_sink),
                                );
                            }
                        }),
                )
                .child(
                    IconButton::new("runbooks-drawer-new", IconName::Plus, ct)
                        .variant(ButtonVariant::Subtle)
                        .size(ControlSize::Sm)
                        .icon_size(ICON_SM)
                        .tooltip(view.msg(RunbooksKey::TooltipNewRunbook))
                        .motion(motion)
                        .on_click(dispatch(sink, RunbooksMessage::OpenNewEditor)),
                )
                .child(
                    IconButton::new("runbooks-drawer-close", IconName::Close, ct)
                        .variant(ButtonVariant::Ghost)
                        .size(ControlSize::Sm)
                        .icon_size(ICON_SM)
                        .tooltip(view.msg(CoreKey::CommonClose))
                        .motion(motion)
                        .on_click(dispatch(sink, RunbooksMessage::CloseDrawer)),
                ),
        );

    // 2. Search + Tag filter strip + Import Conflict policy selector
    let search_sel_sink = Rc::clone(sink);
    let mut filter_bar = div()
        .w_full()
        .flex_shrink_0()
        .px(ui_rem(pad_x))
        .py(ui_rem(gap.clamp(4.0, 8.0)))
        .border_b_1()
        .border_color(theme.divider_hairline)
        .flex()
        .flex_col()
        .gap(ui_rem(6.0))
        .child(
            SearchInput::new(
                "runbooks-drawer-search",
                state.search_edit.text().to_string(),
                IconName::Search,
                ct,
            )
            .selection(
                state.search_edit.selection_anchor(),
                state.search_edit.cursor(),
            )
            .placeholder(view.msg(RunbooksKey::DrawerSearchPlaceholder))
            .clear_icon(IconName::Close)
            .clear_tooltip(view.msg(RunbooksKey::ActionClear))
            .focused(state.drawer_focus == Some(DrawerInputFocus::Search))
            .size(ControlSize::Sm)
            .motion(motion)
            .on_focus(dispatch(
                sink,
                RunbooksMessage::FocusDrawerInput(Some(DrawerInputFocus::Search)),
            ))
            .on_selection_change(move |anchor, cursor, window, cx| {
                search_sel_sink(
                    ACTIONS.message(RunbooksMessage::SetSearchSelection { anchor, cursor }),
                    window,
                    cx,
                );
            })
            .on_clear(dispatch(sink, RunbooksMessage::ClearSearch)),
        );

    let all_tags = state.all_tags();
    if !all_tags.is_empty() {
        let mut tag_row = div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(ui_rem(4.0))
            .child(
                Chip::new("runbooks-tag-all", view.msg(RunbooksKey::DrawerAllTags), ct)
                    .active(state.active_tag.is_none())
                    .bordered(true)
                    .size(ControlSize::Xs)
                    .motion(motion)
                    .on_click(dispatch(sink, RunbooksMessage::SelectTag(None))),
            );
        for (idx, tag) in all_tags.iter().take(8).enumerate() {
            let active = state
                .active_tag
                .as_deref()
                .is_some_and(|t| t.eq_ignore_ascii_case(tag));
            tag_row = tag_row.child(
                Chip::new(
                    SharedString::from(format!("runbooks-tag-{idx}")),
                    SharedString::from(tag.clone()),
                    ct,
                )
                .active(active)
                .bordered(true)
                .size(ControlSize::Xs)
                .motion(motion)
                .on_click(dispatch(
                    sink,
                    RunbooksMessage::SelectTag(Some(tag.clone())),
                )),
            );
        }
        filter_bar = filter_bar.child(tag_row);
    }

    let policy_sink = Rc::clone(sink);
    let conflict_row = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(ui_rem(6.0))
        .child(
            div()
                .text_size(ui_rem(11.0))
                .text_color(theme.text_muted)
                .child(view.msg(RunbooksKey::DrawerConflictLabel)),
        )
        .child(
            SegmentedControl::new(
                "runbooks-conflict-policy",
                vec![
                    SegmentedItem::new(view.msg(RunbooksKey::ConflictRename)),
                    SegmentedItem::new(view.msg(RunbooksKey::ConflictSkip)),
                    SegmentedItem::new(view.msg(RunbooksKey::ConflictOverwrite)),
                ],
                state.config.conflict_policy.index(),
                ct,
            )
            .size(ControlSize::Xs)
            .motion(motion)
            .on_change(move |idx, window, cx| {
                policy_sink(
                    ACTIONS.message(RunbooksMessage::SetConflictPolicy(
                        RunbookImportConflictPolicy::from_index(idx),
                    )),
                    window,
                    cx,
                );
            }),
        );
    filter_bar = filter_bar.child(conflict_row);

    // 3. Scrollable main body: optional status banner + compact runbook selector + active detail
    let mut body = div()
        .id("runbooks-drawer-scroll")
        .flex_1()
        .min_h(ui_rem(0.0))
        .w_full()
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap(ui_rem(gap.clamp(6.0, 10.0)))
        .px(ui_rem(pad_x))
        .py(ui_rem(gap.clamp(6.0, 10.0)));

    if let Some(ref banner) = state.banner {
        match banner.tone {
            BannerTone::Danger => {
                body = body.child(
                    Banner::new("runbooks-status-banner", banner.message.clone(), ct)
                        .tone(Tone::Danger)
                        .icon(IconName::AlertCircle)
                        .motion(motion)
                        .dismiss(
                            IconName::Close,
                            dispatch(sink, RunbooksMessage::DismissBanner),
                        ),
                );
            }
            BannerTone::Success | BannerTone::Info => {
                let text_col = if matches!(banner.tone, BannerTone::Success) {
                    ct.tone_colors(Tone::Success).1
                } else {
                    theme.text_muted
                };
                body = body.child(
                    div()
                        .id("runbooks-status-inline")
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(ui_rem(6.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w(ui_rem(0.0))
                                .text_size(ui_rem(11.0))
                                .text_color(text_col)
                                .truncate()
                                .child(banner.message.clone()),
                        )
                        .child(
                            IconButton::new("runbooks-status-dismiss", IconName::Close, ct)
                                .variant(ButtonVariant::Ghost)
                                .size(ControlSize::Xs)
                                .icon_size(11.0)
                                .motion(motion)
                                .on_click(dispatch(sink, RunbooksMessage::DismissBanner)),
                        ),
                );
            }
        }
    }

    let filtered = state.filtered_runbooks();
    let mut list_section = div().w_full().flex().flex_col().gap(ui_rem(4.0)).child(
        SectionHeader::new(view.msg(RunbooksKey::DrawerLibrarySection), ct)
            .trailing(filtered.len().to_string()),
    );

    if filtered.is_empty() {
        list_section = list_section.child(
            EmptyState::new(view.msg(RunbooksKey::DrawerEmptyTitle), ct)
                .icon(IconName::FileText)
                .motion(motion),
        );
    } else {
        struct RunbookRowData {
            id: String,
            name: String,
            selected: bool,
            step_badge: SharedString,
        }
        let rows: Rc<Vec<RunbookRowData>> = Rc::new(
            filtered
                .iter()
                .map(|rb| RunbookRowData {
                    id: rb.id.clone(),
                    name: rb.name.clone(),
                    selected: state.selected_runbook_id.as_deref() == Some(rb.id.as_str()),
                    step_badge: view.fmt(RunbooksKey::step_count_badge(rb.steps.len())),
                })
                .collect(),
        );
        let edit_tip = view.msg(RunbooksKey::TooltipEditRunbook);
        let del_tip = view.msg(RunbooksKey::TooltipDeleteRunbook);
        let theme_arc = std::sync::Arc::clone(view.theme);
        let density_copy = *density;
        let list_sink = Rc::clone(sink);

        list_section = list_section.child(
            // Wrap `ListSizingBehavior::Infer` + `max_h(...)` VirtualList so Taffy inside
            // the outer scrollable drawer never inflates blank space above the detail pane.
            div().w_full().min_w(ui_rem(0.0)).child(
                VirtualList::uniform_measured_item(
                    "runbooks-library-list",
                    rows.len(),
                    move |idx, _, _| {
                        let Some(rb) = rows.get(idx) else {
                            return div().into_any_element();
                        };
                        render_runbook_list_row(
                            idx,
                            &rb.id,
                            &rb.name,
                            rb.selected,
                            rb.step_badge.clone(),
                            edit_tip.clone(),
                            del_tip.clone(),
                            theme_arc.as_ref(),
                            &density_copy,
                            motion,
                            &list_sink,
                        )
                    },
                )
                .sizing_behavior(ListSizingBehavior::Infer)
                .row_gap(ui_rem(4.0))
                .motion(motion)
                .w_full()
                .max_h(ui_rem(220.0)),
            ),
        );
    }

    body = body
        .child(list_section)
        .child(Divider::horizontal(ct).margin(0.0));

    if let Some(active_rb) = state.selected_runbook() {
        let session_ctx = ActiveSessionCtx {
            session_id: active_sid,
            target: active_target.as_ref(),
            session_title: active_title.as_deref(),
            cwd: active_cwd.as_deref(),
        };
        body = body.child(render_active_runbook_detail(
            state,
            active_rb,
            &template_ctx,
            &session_ctx,
            view,
            sink,
        ));
    } else {
        body = body.child(
            EmptyState::new(view.msg(RunbooksKey::DrawerSelectHint), ct)
                .icon(IconName::FileText)
                .motion(motion),
        );
    }

    let inner = div()
        .size_full()
        .flex()
        .flex_col()
        .child(header)
        .child(filter_bar)
        .child(body.smooth_scroll());

    let mut drawer_theme = *ct;
    drawer_theme.surface = theme.sidebar_bg;
    DrawerContainer::new(DrawerDock::Right, drawer_w, progress, &drawer_theme)
        .motion(motion)
        .child(inner)
        .into_any_element()
}

#[allow(
    clippy::too_many_arguments,
    reason = "runbook row renderer takes index, id/name/selection, pre-localized badges/tooltips, theme, density, motion, and action sink"
)]
fn render_runbook_list_row(
    idx: usize,
    rb_id: &str,
    rb_name: &str,
    selected: bool,
    step_badge: SharedString,
    edit_tip: SharedString,
    del_tip: SharedString,
    theme: &pawsh_ui::ResolvedTheme,
    density: &pawsh_ui::components::DensityMetrics,
    motion: pawsh_ui::MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &theme.components;

    let base_bg = if selected {
        theme.accent_subtle_bg
    } else {
        transparent_black()
    };
    let hover_bg = theme.control_hover_bg;
    let border_col = if selected {
        theme.accent
    } else if theme.palette.high_contrast {
        ct.border_subtle
    } else {
        transparent_black()
    };
    let fg = if selected { theme.accent } else { theme.text };
    let text_muted = theme.text_muted;
    let select_click = dispatch(sink, RunbooksMessage::SelectRunbook(rb_id.to_string()));
    let edit_click = dispatch(sink, RunbooksMessage::OpenEditEditor(rb_id.to_string()));
    let delete_click = dispatch(sink, RunbooksMessage::DeleteRunbook(rb_id.to_string()));
    let name = rb_name.to_string();
    let comp = *ct;
    let row_h = (density.list_row_py * 2.0 + 18.0).max(28.0);
    let row_pad_x = density.list_row_px.clamp(6.0, 10.0);

    with_hover_motion(
        SharedString::from(format!("runbooks-row-{idx}")),
        true,
        &motion,
        move |hover_t| {
            div()
                .id(SharedString::from(format!("runbooks-row-btn-{idx}")))
                .w_full()
                .min_h(ui_rem(row_h))
                .px(ui_rem(row_pad_x))
                .py(ui_rem(3.0))
                .rounded(ui_rem(comp.radius_sm))
                .bg(if selected {
                    base_bg
                } else {
                    lerp_hsla(base_bg, hover_bg, hover_t)
                })
                .border_1()
                .border_color(border_col)
                .flex()
                .items_center()
                .justify_between()
                .gap(ui_rem(6.0))
                .cursor_pointer()
                .on_click(move |_, window, cx| select_click(window, cx))
                .child(
                    div()
                        .flex_1()
                        .min_w(ui_rem(0.0))
                        .flex()
                        .items_center()
                        .gap(ui_rem(5.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w(ui_rem(0.0))
                                .text_size(ui_rem(12.0))
                                .font_weight(if selected {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .text_color(fg)
                                .truncate()
                                .child(name.clone()),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_size(ui_rem(10.5))
                                .text_color(text_muted)
                                .child(step_badge.clone()),
                        ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap(ui_rem(2.0))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            IconButton::new(
                                SharedString::from(format!("runbooks-row-edit-{idx}")),
                                IconName::Edit,
                                &comp,
                            )
                            .variant(ButtonVariant::Ghost)
                            .size(ControlSize::Xs)
                            .icon_size(11.0)
                            .tooltip(edit_tip.clone())
                            .motion(motion)
                            .on_click(move |window, cx| edit_click(window, cx)),
                        )
                        .child(
                            IconButton::new(
                                SharedString::from(format!("runbooks-row-del-{idx}")),
                                IconName::Trash,
                                &comp,
                            )
                            .variant(ButtonVariant::Ghost)
                            .size(ControlSize::Xs)
                            .icon_size(11.0)
                            .tooltip(del_tip.clone())
                            .motion(motion)
                            .on_click(move |window, cx| delete_click(window, cx)),
                        ),
                )
        },
    )
    .into_any_element()
}

#[derive(Clone)]
struct ActiveSessionCtx<'a> {
    session_id: Option<SessionId>,
    target: Option<&'a SessionTarget>,
    session_title: Option<&'a str>,
    cwd: Option<&'a str>,
}

fn render_active_runbook_detail(
    state: &RunbooksRuntime,
    rb: &Runbook,
    template_ctx: &TemplateContext,
    session_ctx: &ActiveSessionCtx<'_>,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let density = view.density();
    let motion = view.effective_motion();
    let gap = density.form_field_gap;

    let mut detail = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(gap.clamp(6.0, 10.0)));

    // Overview card: runbook title + description + tags
    let mut overview = div().w_full().flex().flex_col().gap(ui_rem(4.0)).child(
        div()
            .w_full()
            .min_w(ui_rem(0.0))
            .text_size(ui_rem(13.5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(ct.text)
            .truncate()
            .child(rb.name.clone()),
    );
    if !rb.description.trim().is_empty() {
        overview = overview.child(
            div()
                .w_full()
                .text_size(ui_rem(11.5))
                .text_color(theme.text_muted)
                .line_height(relative(1.35))
                .child(rb.description.clone()),
        );
    }
    if !rb.tags.is_empty() {
        let mut tags_el = div().w_full().flex().flex_wrap().gap(ui_rem(6.0));
        for tag in &rb.tags {
            tags_el = tags_el.child(
                div()
                    .text_size(ui_rem(10.5))
                    .text_color(theme.text_muted)
                    .child(format!("#{tag}")),
            );
        }
        overview = overview.child(tags_el);
    }
    detail = detail.child(overview);

    // Parameter inputs bar (SegmentedControl for choice/enum vars, TextInput for text vars)
    let params = rb.effective_params();
    if !params.is_empty() {
        let values = state.param_values_for(rb);
        let mut params_card = Card::new(ct)
            .padding(density.card_pad.clamp(8.0, 12.0))
            .gap(6.0)
            .child(
                SectionHeader::new(view.msg(RunbooksKey::DrawerParamsSection), ct)
                    .trailing_element(
                        Button::new(
                            "runbooks-reset-params",
                            view.msg(RunbooksKey::ActionResetParams),
                            ct,
                        )
                        .variant(ButtonVariant::Ghost)
                        .size(ControlSize::Xs)
                        .icon(IconName::RotateCcw)
                        .motion(motion)
                        .on_click(dispatch(sink, RunbooksMessage::ResetParams(rb.id.clone()))),
                    ),
            );

        for (p_idx, param) in params.iter().enumerate() {
            let current_val = values.get(&param.name).cloned().unwrap_or_default();
            params_card = params_card.child(render_param_input(
                p_idx,
                rb,
                param,
                &current_val,
                state,
                view,
                sink,
            ));
        }

        detail = detail.child(params_card);
    }

    // Ordered steps list
    let mut steps_section = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(gap.clamp(6.0, 10.0)))
        .child(
            SectionHeader::new(view.msg(RunbooksKey::DrawerStepsSection), ct)
                .trailing(rb.steps.len().to_string()),
        );

    for (s_idx, step) in rb.steps.iter().enumerate() {
        let rendered = state.render_step_command(rb, step, template_ctx);
        let status = state
            .step_statuses
            .get(&(rb.id.clone(), step.id.clone()))
            .copied()
            .unwrap_or_default();
        steps_section = steps_section.child(render_step_card(
            StepCardInput {
                idx: s_idx,
                rb,
                step,
                rendered_command: &rendered,
                status,
                session_ctx,
            },
            view,
            sink,
        ));
    }

    detail = detail.child(steps_section);
    detail.into_any_element()
}

fn render_param_input(
    idx: usize,
    rb: &Runbook,
    param: &RunbookParam,
    current_val: &str,
    state: &RunbooksRuntime,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let motion = view.effective_motion();
    let label = param.display_label().to_string();

    let mut row = div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .flex_col()
        .gap(ui_rem(3.0))
        .child(
            div()
                .text_size(ui_rem(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(ct.text)
                .child(label),
        );

    if param.is_choice() {
        let selected_idx = param
            .choices
            .iter()
            .position(|c| c == current_val)
            .unwrap_or(0);
        let rb_id = rb.id.clone();
        let pname = param.name.clone();
        let choices = param.choices.clone();
        let choice_sink = Rc::clone(sink);

        row = row.child(
            SegmentedControl::new(
                SharedString::from(format!("runbooks-param-choice-{idx}")),
                param
                    .choices
                    .iter()
                    .map(|opt| SegmentedItem::new(SharedString::from(opt.clone())))
                    .collect(),
                selected_idx,
                ct,
            )
            .size(ControlSize::Xs)
            .motion(motion)
            .on_change(move |choice_idx, window, cx| {
                if let Some(val) = choices.get(choice_idx) {
                    choice_sink(
                        ACTIONS.message(RunbooksMessage::SetParamChoice {
                            runbook_id: rb_id.clone(),
                            param_name: pname.clone(),
                            value: val.clone(),
                        }),
                        window,
                        cx,
                    );
                }
            }),
        );
    } else {
        let edit_state = state
            .param_edits
            .get(&rb.id)
            .and_then(|m| m.get(&param.name));
        let text_val = edit_state.map_or_else(|| current_val.to_string(), |e| e.text().to_string());
        let anchor = edit_state.and_then(pawsh_ui::components::TextEditState::selection_anchor);
        let cursor = edit_state.map_or(text_val.len(), pawsh_ui::components::TextEditState::cursor);
        let focused = state.drawer_focus == Some(DrawerInputFocus::Param(param.name.clone()));

        let rb_id = rb.id.clone();
        let pname_focus = param.name.clone();
        let pname_sel = param.name.clone();
        let sel_sink = Rc::clone(sink);

        row = row.child(
            TextInput::new(
                SharedString::from(format!("runbooks-param-input-{idx}")),
                text_val,
                ct,
            )
            .selection(anchor, cursor)
            .placeholder(view.fmt(RunbooksKey::param_placeholder(&param.name)))
            .focused(focused)
            .size(ControlSize::Sm)
            .motion(motion)
            .on_focus(dispatch(
                sink,
                RunbooksMessage::FocusDrawerInput(Some(DrawerInputFocus::Param(pname_focus))),
            ))
            .on_selection_change(move |a, c, window, cx| {
                sel_sink(
                    ACTIONS.message(RunbooksMessage::SetParamSelection {
                        runbook_id: rb_id.clone(),
                        param_name: pname_sel.clone(),
                        anchor: a,
                        cursor: c,
                    }),
                    window,
                    cx,
                );
            }),
        );
    }

    row.into_any_element()
}

#[derive(Clone, Copy)]
struct StepCardInput<'a> {
    idx: usize,
    rb: &'a Runbook,
    step: &'a RunbookStep,
    rendered_command: &'a str,
    status: StepRunStatus,
    session_ctx: &'a ActiveSessionCtx<'a>,
}

fn render_step_card(
    input: StepCardInput<'_>,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let StepCardInput {
        idx,
        rb,
        step,
        rendered_command,
        status,
        session_ctx,
    } = input;
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let density = view.density();
    let motion = view.effective_motion();

    let make_req = || {
        Box::new(StepActionRequest {
            runbook_id: rb.id.clone(),
            step_id: step.id.clone(),
            active_session: session_ctx.session_id,
            target: session_ctx.target.cloned(),
            session_title: session_ctx.session_title.map(ToString::to_string),
            cwd: session_ctx.cwd.map(ToString::to_string),
        })
    };

    let status_badge: Option<AnyElement> = match status {
        StepRunStatus::Idle => None,
        StepRunStatus::Copied => Some(
            Badge::new(view.msg(RunbooksKey::StepStatusCopied), ct)
                .tone(Tone::Neutral)
                .bordered(true)
                .size(ControlSize::Xs)
                .into_any_element(),
        ),
        StepRunStatus::Inserted => Some(
            Badge::new(view.msg(RunbooksKey::StepStatusInserted), ct)
                .tone(Tone::Accent)
                .bordered(true)
                .size(ControlSize::Xs)
                .into_any_element(),
        ),
        StepRunStatus::Executed => Some(
            Badge::new(view.msg(RunbooksKey::StepStatusExecuted), ct)
                .tone(Tone::Success)
                .icon(IconName::Check)
                .bordered(true)
                .size(ControlSize::Xs)
                .into_any_element(),
        ),
    };

    let mut header_right = div()
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(ui_rem(6.0))
        .child(
            div()
                .font_family("monospace")
                .text_size(ui_rem(10.5))
                .text_color(theme.text_muted)
                .child(step.language.clone()),
        );
    if let Some(sb) = status_badge {
        header_right = header_right.child(sb);
    }

    let step_header = div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .gap(ui_rem(6.0))
        .child(
            div()
                .flex_1()
                .min_w(ui_rem(0.0))
                .flex()
                .items_center()
                .gap(ui_rem(6.0))
                .child(
                    div()
                        .flex_shrink_0()
                        .font_family("monospace")
                        .text_size(ui_rem(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text_muted)
                        .child(format!("{}.", idx + 1)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(ui_rem(0.0))
                        .text_size(ui_rem(12.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(ct.text)
                        .truncate()
                        .child(step.title.clone()),
                ),
        )
        .child(header_right);

    let code_block = div()
        .w_full()
        .min_w(ui_rem(0.0))
        .px(ui_rem(8.0))
        .py(ui_rem(6.0))
        .rounded(ui_rem(ct.radius_sm))
        .bg(ct.bg)
        .border_1()
        .border_color(if theme.palette.high_contrast {
            ct.border_subtle
        } else {
            theme.divider_hairline
        })
        .font_family(platform_mono_font())
        .text_size(ui_rem(11.5))
        .line_height(relative(1.35))
        .text_color(ct.text)
        .overflow_hidden()
        .child(rendered_command.to_string());

    let has_session = session_ctx.session_id.is_some();
    let actions_row = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_end()
        .gap(ui_rem(5.0))
        .child(
            Button::new(
                SharedString::from(format!("runbooks-step-copy-{idx}")),
                view.msg(RunbooksKey::ActionCopy),
                ct,
            )
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Xs)
            .icon(IconName::Copy)
            .tooltip(view.msg(RunbooksKey::TooltipCopyStep))
            .motion(motion)
            .on_click(dispatch(sink, RunbooksMessage::CopyStep(make_req()))),
        )
        .child(
            Button::new(
                SharedString::from(format!("runbooks-step-insert-{idx}")),
                view.msg(RunbooksKey::ActionInsert),
                ct,
            )
            .variant(ButtonVariant::Subtle)
            .size(ControlSize::Xs)
            .icon(IconName::ClipboardPaste)
            .disabled(!has_session)
            .tooltip(view.msg(RunbooksKey::TooltipInsertPrompt))
            .motion(motion)
            .on_click(dispatch(sink, RunbooksMessage::InsertStep(make_req()))),
        )
        .child(
            Button::new(
                SharedString::from(format!("runbooks-step-run-{idx}")),
                view.msg(RunbooksKey::ActionRun),
                ct,
            )
            .variant(ButtonVariant::Primary)
            .size(ControlSize::Xs)
            .icon(IconName::Play)
            .disabled(!has_session)
            .tooltip(view.msg(RunbooksKey::TooltipRunGuarded))
            .motion(motion)
            .on_click(dispatch(sink, RunbooksMessage::RunStepGuarded(make_req()))),
        );

    let mut card = Card::new(ct)
        .padding(density.card_pad.clamp(8.0, 12.0))
        .gap(6.0)
        .child(step_header);

    if !step.notes.trim().is_empty() {
        card = card.child(
            div()
                .w_full()
                .text_size(ui_rem(11.5))
                .text_color(theme.text_muted)
                .line_height(relative(1.35))
                .child(step.notes.clone()),
        );
    }

    card.child(code_block).child(actions_row).into_any_element()
}
