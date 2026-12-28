//! Dockable Left/Right History Side Panel UI and titlebar toggle button for `pawsh.history`.

use crate::PLUGIN_ID;
use crate::i18n::HistoryPanelKey;
use crate::state::{
    ActiveSessionContext, HistoryPanelConfig, HistoryPanelMessage, HistoryPanelUiState,
    HistoryScopeFilter, is_local_history_record,
};
use gpui_kit::{
    AnyElement, ElementId, FontWeight, HighlightStyle, InteractiveElement, IntoElement,
    MouseButton, ParentElement, SharedString, Styled, StyledText, div, px,
};
use pawsh_config::SidePanelDock;
use pawsh_core::history::{format_relative_time_en, format_relative_time_zh_cn};
use pawsh_core::{
    HistoryDateFilter, HistoryMatch, Locale, SessionId, format_duration_ms, unix_epoch_ms,
};
use pawsh_plugin_api::PluginActions;
use pawsh_ui::components::{
    Badge, Banner, ButtonVariant, Chip, ControlSize, DrawerContainer, DrawerDock, EmptyState,
    IconButton, SearchInput, Tone, VirtualList, VirtualScrollHandle,
};
use pawsh_ui::motion::MotionPolicy;
use pawsh_ui::ui_rem;
use pawsh_ui::{
    BASE_UI_REM_PX, HostActionSink, ICON_SM, ICON_TOOLBAR, IconName, ResolvedTheme,
    WorkspaceRenderView, render_icon,
};
use std::rc::Rc;
use std::sync::Arc;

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
    msg: HistoryPanelMessage,
) -> impl Fn(&mut gpui_kit::Window, &mut gpui_kit::App) + 'static {
    let sink = Rc::clone(sink);
    move |window, cx| {
        sink(ACTIONS.message(msg.clone()), window, cx);
    }
}

/// Renders the titlebar icon toggle button in `TitlebarSlot::Right`.
pub fn render_titlebar_toggle(
    panel_open: bool,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let motion = view.effective_motion();
    let tip = view.msg(HistoryPanelKey::TooltipTogglePanel);
    let btn_box = view.chrome_metrics().titlebar_btn_box;
    let shortcut = if cfg!(target_os = "macos") {
        "⌘⌥H"
    } else {
        "Ctrl+Alt+H"
    };

    div()
        .flex_shrink_0()
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .child(
            IconButton::new(
                "history-panel-titlebar-toggle",
                IconName::History,
                &theme.components,
            )
            .variant(ButtonVariant::Ghost)
            .box_size(btn_box)
            .icon_size(ICON_TOOLBAR)
            .active(panel_open)
            .tooltip_with_shortcut(tip.clone(), shortcut)
            .a11y_label(tip)
            .motion(motion)
            .on_click(dispatch(sink, HistoryPanelMessage::TogglePanel)),
        )
        .into_any_element()
}

fn scope_label_key(scope: HistoryScopeFilter) -> HistoryPanelKey {
    match scope {
        HistoryScopeFilter::All => HistoryPanelKey::ScopeAll,
        HistoryScopeFilter::Local => HistoryPanelKey::ScopeLocal,
        HistoryScopeFilter::Remote => HistoryPanelKey::ScopeRemote,
        HistoryScopeFilter::ThisHost => HistoryPanelKey::ScopeThisHost,
        HistoryScopeFilter::ThisCwd => HistoryPanelKey::ScopeThisCwd,
        HistoryScopeFilter::FailedOnly => HistoryPanelKey::ScopeFailed,
    }
}

fn date_label_key(date: HistoryDateFilter) -> HistoryPanelKey {
    match date {
        HistoryDateFilter::All => HistoryPanelKey::DateAll,
        HistoryDateFilter::Today => HistoryPanelKey::DateToday,
        HistoryDateFilter::Last7Days => HistoryPanelKey::Date7d,
        HistoryDateFilter::Last30Days => HistoryPanelKey::Date30d,
    }
}

fn format_relative_age(timestamp_ms: i64, now_ms: i64, locale: Locale) -> String {
    match locale {
        Locale::ZhCn => format_relative_time_zh_cn(timestamp_ms, now_ms),
        _ => format_relative_time_en(timestamp_ms, now_ms),
    }
}

/// Borrowed inputs for [`render_history_panel`].
pub struct HistoryPanelRenderProps<'a> {
    pub config: &'a HistoryPanelConfig,
    pub ui: &'a HistoryPanelUiState,
    pub scroll_handle: &'a VirtualScrollHandle,
    pub active_ctx: &'a ActiveSessionContext,
    pub results: Rc<[HistoryMatch]>,
    pub progress: f32,
}

/// Renders the dockable Left OR Right History Side Panel wrapped in [`DrawerContainer`].
pub fn render_history_panel(
    props: &HistoryPanelRenderProps<'_>,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let config = props.config;
    let ui = props.ui;
    let active_ctx = props.active_ctx;
    let results = &props.results;
    let progress = props.progress;
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let density = view.density();
    let motion = view.effective_motion();
    let locale = view.i18n.locale();
    let now_ms = i64::try_from(unix_epoch_ms()).unwrap_or(i64::MAX);

    let effective_dock = view.effective_panel_dock(PLUGIN_ID, crate::DEFAULT_PANEL_DOCK);
    let drawer_dock = match effective_dock {
        SidePanelDock::Left => DrawerDock::Left,
        SidePanelDock::Right => DrawerDock::Right,
    };

    let drawer_w = view
        .viewport_metrics()
        .clamp_drawer_width_rems(config.panel_width_px.clamp(240.0, 520.0), 0.45, 240.0)
        .0
        * BASE_UI_REM_PX;

    let is_fetching = ui.fetching_remote_host.is_some();

    // 1. Header bar: icon + title + count badge + Fetch Remote (when remote) + Dock Left/Right + Close
    let (dock_icon, dock_tip) = match effective_dock {
        SidePanelDock::Left => (
            IconName::PanelRight,
            view.msg(HistoryPanelKey::TooltipMoveRight),
        ),
        SidePanelDock::Right => (
            IconName::PanelLeft,
            view.msg(HistoryPanelKey::TooltipMoveLeft),
        ),
    };
    let close_tip = view.msg(HistoryPanelKey::TooltipClose);

    let mut header_actions = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(ui_rem(2.0))
        .flex_shrink_0();

    if active_ctx.is_remote
        && config.allow_remote_fetch
        && let (Some(sid), Some(host)) = (active_ctx.session_id, active_ctx.host_label.clone())
    {
        let fetch_tip = if is_fetching {
            view.msg(HistoryPanelKey::TooltipFetchingRemote)
        } else {
            view.msg(HistoryPanelKey::TooltipFetchRemote)
        };
        header_actions = header_actions.child(
            IconButton::new("history-panel-fetch-remote", IconName::Download, ct)
                .variant(ButtonVariant::Ghost)
                .size(ControlSize::Sm)
                .icon_size(ICON_SM)
                .disabled(!active_ctx.can_fetch_remote || is_fetching)
                .tooltip(fetch_tip.clone())
                .a11y_label(fetch_tip)
                .motion(motion)
                .on_click(dispatch(
                    sink,
                    HistoryPanelMessage::FetchRemoteHistory {
                        session_id: sid,
                        host_label: host,
                    },
                )),
        );
    }

    header_actions = header_actions
        .child(
            IconButton::new("history-panel-toggle-dock", dock_icon, ct)
                .variant(ButtonVariant::Ghost)
                .size(ControlSize::Sm)
                .icon_size(ICON_SM)
                .tooltip(dock_tip.clone())
                .a11y_label(dock_tip)
                .motion(motion)
                .on_click(dispatch(sink, HistoryPanelMessage::ToggleDockSide)),
        )
        .child(
            IconButton::new("history-panel-close", IconName::Close, ct)
                .variant(ButtonVariant::Ghost)
                .size(ControlSize::Sm)
                .icon_size(ICON_SM)
                .tooltip(close_tip.clone())
                .a11y_label(close_tip)
                .motion(motion)
                .on_click(dispatch(sink, HistoryPanelMessage::ClosePanel)),
        );

    let header = div()
        .h(ui_rem(density.sidebar_header_h))
        .w_full()
        .flex_shrink_0()
        .px(ui_rem(10.0))
        .border_b_1()
        .border_color(theme.divider_hairline)
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(ui_rem(6.0))
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .flex_row()
                .items_center()
                .gap(ui_rem(6.0))
                .child(render_icon(IconName::History, ICON_TOOLBAR, theme.accent))
                .child(
                    div()
                        .min_w(px(0.0))
                        .text_size(ui_rem(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(ct.text)
                        .whitespace_nowrap()
                        .truncate()
                        .child(view.msg(HistoryPanelKey::PanelTitle)),
                )
                .child(
                    Badge::new(results.len().to_string(), ct)
                        .tone(Tone::Neutral)
                        .size(ControlSize::Xs),
                ),
        )
        .child(header_actions);

    // 2. Active session context strip (Local vs Remote indicator + host/shell + CWD)
    let session_strip = render_active_session_strip(active_ctx, view, theme);

    // 3. Search input + scope filter chips + date filter chips
    let search_sel_sink = Rc::clone(sink);
    let search_placeholder = view.msg(HistoryPanelKey::SearchPlaceholder);
    let search_input = SearchInput::new(
        "history-panel-search",
        ui.search.text().to_string(),
        IconName::Search,
        ct,
    )
    .selection(ui.search.selection_anchor(), ui.search.cursor())
    .placeholder(search_placeholder.clone())
    .a11y_label(search_placeholder)
    .clear_icon(IconName::Close)
    .clear_tooltip(view.msg(HistoryPanelKey::ClearSearch))
    .focused(ui.search_focused)
    .size(ControlSize::Sm)
    .motion(motion)
    .on_focus(dispatch(sink, HistoryPanelMessage::FocusSearch(true)))
    .on_selection_change(move |anchor, cursor, window, cx| {
        search_sel_sink(
            ACTIONS.message(HistoryPanelMessage::SetSearchSelection { anchor, cursor }),
            window,
            cx,
        );
    })
    .on_clear(dispatch(sink, HistoryPanelMessage::ClearSearch));

    let has_host = active_ctx.host_label.is_some();
    let has_cwd = active_ctx.cwd.is_some();

    let mut scope_row = div()
        .w_full()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(ui_rem(4.0));

    for (idx, scope) in HistoryScopeFilter::ALL.into_iter().enumerate() {
        let disabled = match scope {
            HistoryScopeFilter::ThisHost => !has_host,
            HistoryScopeFilter::ThisCwd => !has_cwd,
            _ => false,
        };
        let label = view.msg(scope_label_key(scope));
        let mut chip = Chip::new(("history-scope-chip", idx), label.clone(), ct)
            .size(ControlSize::Xs)
            .bordered(true)
            .active(ui.scope == scope && !disabled)
            .disabled(disabled)
            .a11y_label(label)
            .motion(motion)
            .on_click(dispatch(sink, HistoryPanelMessage::SetScope(scope)));
        match scope {
            HistoryScopeFilter::Local => chip = chip.icon(IconName::Terminal),
            HistoryScopeFilter::Remote => chip = chip.icon(IconName::Server),
            HistoryScopeFilter::ThisCwd => chip = chip.icon(IconName::Folder),
            HistoryScopeFilter::FailedOnly => chip = chip.icon(IconName::AlertCircle),
            HistoryScopeFilter::All | HistoryScopeFilter::ThisHost => {}
        }
        scope_row = scope_row.child(chip);
    }

    let mut date_row = div()
        .w_full()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(ui_rem(4.0));

    for (idx, date_opt) in HistoryDateFilter::ALL.into_iter().enumerate() {
        let label = view.msg(date_label_key(date_opt));
        date_row = date_row.child(
            Chip::new(("history-date-chip", idx), label.clone(), ct)
                .size(ControlSize::Xs)
                .bordered(false)
                .active(ui.date_filter == date_opt)
                .a11y_label(label)
                .motion(motion)
                .on_click(dispatch(sink, HistoryPanelMessage::SetDateFilter(date_opt))),
        );
    }

    let controls_bar = div()
        .w_full()
        .flex_shrink_0()
        .px(ui_rem(8.0))
        .py(ui_rem(density.scale_custom_pad(7.0, 5.0)))
        .border_b_1()
        .border_color(theme.divider_hairline)
        .flex()
        .flex_col()
        .gap(ui_rem(density.scale_custom_gap(6.0, 4.0)))
        .child(search_input)
        .child(scope_row)
        .child(date_row);

    // 4. Optional status / error banners
    let mut banners = div().w_full().flex_shrink_0().flex().flex_col();
    if let Some(ref host) = ui.fetching_remote_host {
        banners = banners.child(
            div().px(ui_rem(8.0)).pt(ui_rem(6.0)).child(
                Banner::new(
                    "history-panel-fetching-banner",
                    view.fmt(HistoryPanelKey::banner_fetching(host)),
                    ct,
                )
                .tone(Tone::Accent)
                .motion(motion),
            ),
        );
    }
    if let Some(ref err) = ui.inline_error {
        banners = banners.child(
            div().px(ui_rem(8.0)).pt(ui_rem(6.0)).child(
                Banner::new("history-panel-error-banner", err.clone(), ct)
                    .tone(Tone::Warning)
                    .motion(motion)
                    .dismiss(
                        IconName::Close,
                        dispatch(sink, HistoryPanelMessage::DismissInlineError),
                    ),
            ),
        );
    }

    // 5. Scrollable history list
    let list_body: AnyElement = if results.is_empty() {
        let mut empty = EmptyState::new(view.msg(HistoryPanelKey::EmptyTitle), ct)
            .description(view.msg(HistoryPanelKey::EmptyDesc))
            .icon(IconName::History)
            .motion(motion);
        if active_ctx.can_fetch_remote
            && !is_fetching
            && let (Some(sid), Some(host)) = (active_ctx.session_id, active_ctx.host_label.clone())
        {
            empty = empty.action(
                view.msg(HistoryPanelKey::EmptyFetchRemoteAction),
                dispatch(
                    sink,
                    HistoryPanelMessage::FetchRemoteHistory {
                        session_id: sid,
                        host_label: host,
                    },
                ),
            );
        }
        div()
            .id("history-panel-empty")
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .p(ui_rem(12.0))
            .flex()
            .items_center()
            .justify_center()
            .child(empty)
            .into_any_element()
    } else {
        let hl_style = HighlightStyle {
            color: Some(ct.accent),
            font_weight: Some(FontWeight::BOLD),
            background_color: Some(if ct.high_contrast {
                ct.accent_subtle
            } else {
                ct.accent.alpha(0.18)
            }),
            ..HighlightStyle::default()
        };

        let results_rc = Rc::clone(&props.results);
        let item_count = results_rc.len();
        let selected_index = ui.selected_index;
        let active_session_id = active_ctx.session_id;
        let theme_arc = Arc::clone(view.theme);
        let sink_rc = Rc::clone(sink);
        let density_copy = *density;
        let row_labels = HistoryRowLabels {
            insert_tip: view.msg(HistoryPanelKey::ActionInsert),
            run_tip: view.msg(HistoryPanelKey::ActionRun),
            copy_tip: view.msg(HistoryPanelKey::ActionCopy),
            delete_tip: view.msg(HistoryPanelKey::ActionDelete),
            local_badge: view.msg(HistoryPanelKey::SessionLocalBadge),
            remote_badge: view.msg(HistoryPanelKey::SessionRemoteBadge),
        };

        VirtualList::uniform_measured_item(
            "history-panel-list-scroll",
            item_count,
            move |idx, _, _| {
                let Some(item) = results_rc.get(idx) else {
                    return div().into_any_element();
                };
                render_history_row(
                    &HistoryRowProps {
                        idx,
                        item,
                        is_selected: idx == selected_index,
                        active_session_id,
                        now_ms,
                        locale,
                        hl_style,
                        density: density_copy,
                        motion,
                    },
                    &row_labels,
                    theme_arc.as_ref(),
                    &sink_rc,
                )
            },
        )
        .row_gap(ui_rem(density.scale_custom_gap(4.0, 2.0)))
        .motion(motion)
        .track_scroll(props.scroll_handle)
        .flex_1()
        .min_h(px(0.0))
        .w_full()
        .px(ui_rem(6.0))
        .py(ui_rem(6.0))
        .into_any_element()
    };

    // 6. Compact keyboard hint footer
    let footer = div()
        .w_full()
        .flex_shrink_0()
        .px(ui_rem(10.0))
        .py(ui_rem(density.scale_custom_pad(5.0, 3.0)))
        .border_t_1()
        .border_color(theme.divider_hairline)
        .text_size(ui_rem(10.0))
        .text_color(ct.text_muted)
        .truncate()
        .child(view.msg(HistoryPanelKey::FooterHint));

    let body = div()
        .id("history-panel-body")
        .size_full()
        .flex()
        .flex_col()
        .overflow_hidden()
        .child(header)
        .child(session_strip)
        .child(controls_bar)
        .child(banners)
        .child(list_body)
        .child(footer);

    let mut drawer_theme = *ct;
    drawer_theme.surface = theme.sidebar_bg;
    DrawerContainer::new(drawer_dock, drawer_w, progress, &drawer_theme)
        .motion(motion)
        .child(body)
        .into_any_element()
}

fn render_active_session_strip(
    active_ctx: &ActiveSessionContext,
    view: &WorkspaceRenderView<'_>,
    theme: &ResolvedTheme,
) -> AnyElement {
    let ct = &theme.components;
    let mut row = div()
        .w_full()
        .flex_shrink_0()
        .px(ui_rem(10.0))
        .py(ui_rem(5.0))
        .border_b_1()
        .border_color(theme.divider_hairline)
        .flex()
        .flex_row()
        .items_center()
        .gap(ui_rem(6.0))
        .overflow_hidden();

    if active_ctx.session_id.is_none() {
        return row
            .child(
                div()
                    .text_size(ui_rem(10.5))
                    .text_color(ct.text_muted)
                    .child(view.msg(HistoryPanelKey::SessionNoActive)),
            )
            .into_any_element();
    }

    if active_ctx.is_remote {
        let host = active_ctx
            .host_label
            .as_deref()
            .or(active_ctx.transport_id.as_deref())
            .unwrap_or("remote");
        let label = format!("{} · {host}", view.msg(HistoryPanelKey::SessionRemoteBadge));
        row = row.child(
            Badge::new(label, ct)
                .tone(Tone::Accent)
                .icon(IconName::Server)
                .max_width(160.0)
                .size(ControlSize::Xs),
        );
    } else {
        let label = if let Some(ref shell) = active_ctx.shell_name {
            format!("{} · {shell}", view.msg(HistoryPanelKey::SessionLocalBadge))
        } else {
            view.msg(HistoryPanelKey::SessionLocalBadge).to_string()
        };
        row = row.child(
            Badge::new(label, ct)
                .tone(Tone::Neutral)
                .icon(IconName::Terminal)
                .max_width(140.0)
                .size(ControlSize::Xs),
        );
    }

    if let Some(ref cwd) = active_ctx.cwd {
        row = row.child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .text_size(ui_rem(10.5))
                .font_family(platform_mono_font())
                .text_color(ct.text_muted)
                .whitespace_nowrap()
                .truncate()
                .child(cwd.clone()),
        );
    }

    row.into_any_element()
}

struct HistoryRowLabels {
    insert_tip: SharedString,
    run_tip: SharedString,
    copy_tip: SharedString,
    delete_tip: SharedString,
    local_badge: SharedString,
    remote_badge: SharedString,
}

struct HistoryRowProps<'a> {
    idx: usize,
    item: &'a HistoryMatch,
    is_selected: bool,
    active_session_id: Option<SessionId>,
    now_ms: i64,
    locale: Locale,
    hl_style: HighlightStyle,
    density: pawsh_ui::components::DensityMetrics,
    motion: MotionPolicy,
}

fn render_history_row(
    props: &HistoryRowProps<'_>,
    labels: &HistoryRowLabels,
    theme: &ResolvedTheme,
    sink: &HostActionSink,
) -> AnyElement {
    let idx = props.idx;
    let item = props.item;
    let is_selected = props.is_selected;
    let active_session_id = props.active_session_id;
    let now_ms = props.now_ms;
    let locale = props.locale;
    let hl_style = props.hl_style;
    let motion = props.motion;
    let ct = &theme.components;
    let density = props.density;
    let rec = &item.record;
    let record_id = rec.id;
    let mono = platform_mono_font();

    let row_bg = if is_selected {
        ct.accent_subtle
    } else {
        ct.surface.alpha(0.0)
    };
    let row_border = if is_selected {
        if ct.high_contrast {
            ct.accent
        } else {
            ct.accent.alpha(0.55)
        }
    } else if ct.high_contrast {
        ct.border_subtle
    } else {
        ct.border_subtle.alpha(0.0)
    };

    let single_line = rec.command.replace(['\r', '\n'], " ⏎ ");
    let cmd_el: AnyElement =
        if item.match_ranges.is_empty() || single_line.len() != rec.command.len() {
            div()
                .w_full()
                .min_w(px(0.0))
                .truncate()
                .font_family(mono)
                .text_size(ui_rem(11.5))
                .text_color(ct.text)
                .child(single_line)
                .into_any_element()
        } else {
            let highlights: Vec<_> = item
                .match_ranges
                .iter()
                .filter(|r| {
                    r.start < r.end
                        && r.end <= rec.command.len()
                        && rec.command.is_char_boundary(r.start)
                        && rec.command.is_char_boundary(r.end)
                })
                .map(|r| (r.clone(), hl_style))
                .collect();
            div()
                .w_full()
                .min_w(px(0.0))
                .overflow_hidden()
                .whitespace_nowrap()
                .font_family(mono)
                .text_size(ui_rem(11.5))
                .text_color(ct.text)
                .child(StyledText::new(rec.command.clone()).with_highlights(highlights))
                .into_any_element()
        };

    // Row inline action buttons (Insert, Run, Copy, Delete)
    let has_session = active_session_id.is_some();
    let insert_tip = labels.insert_tip.clone();
    let run_tip = labels.run_tip.clone();
    let copy_tip = labels.copy_tip.clone();
    let delete_tip = labels.delete_tip.clone();

    let mut actions = div()
        .flex_shrink_0()
        .flex()
        .flex_row()
        .items_center()
        .gap(ui_rem(1.5))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());

    if let Some(sid) = active_session_id {
        let ins_cmd = rec.command.clone();
        let run_cmd = rec.command.clone();
        actions = actions
            .child(
                IconButton::new(("hist-ins", record_id), IconName::CornerDownLeft, ct)
                    .variant(ButtonVariant::Ghost)
                    .box_size(22.0)
                    .icon_size(12.0)
                    .tooltip(insert_tip.clone())
                    .a11y_label(insert_tip)
                    .motion(motion)
                    .on_click(dispatch(
                        sink,
                        HistoryPanelMessage::InsertCommand {
                            session_id: sid,
                            command: ins_cmd,
                        },
                    )),
            )
            .child(
                IconButton::new(("hist-run", record_id), IconName::Play, ct)
                    .variant(ButtonVariant::Ghost)
                    .box_size(22.0)
                    .icon_size(12.0)
                    .tooltip(run_tip.clone())
                    .a11y_label(run_tip)
                    .motion(motion)
                    .on_click(dispatch(
                        sink,
                        HistoryPanelMessage::RunCommand {
                            session_id: sid,
                            command: run_cmd,
                        },
                    )),
            );
    }

    let copy_cmd = rec.command.clone();
    actions = actions
        .child(
            IconButton::new(("hist-copy", record_id), IconName::Copy, ct)
                .variant(ButtonVariant::Ghost)
                .box_size(22.0)
                .icon_size(12.0)
                .tooltip(copy_tip.clone())
                .a11y_label(copy_tip)
                .motion(motion)
                .on_click(dispatch(sink, HistoryPanelMessage::CopyCommand(copy_cmd))),
        )
        .child(
            IconButton::new(("hist-del", record_id), IconName::Trash, ct)
                .variant(ButtonVariant::Ghost)
                .box_size(22.0)
                .icon_size(12.0)
                .danger_hover(true)
                .tooltip(delete_tip.clone())
                .a11y_label(delete_tip)
                .motion(motion)
                .on_click(dispatch(sink, HistoryPanelMessage::DeleteEntry(record_id))),
        );

    let top_row = div()
        .w_full()
        .min_w(px(0.0))
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(ui_rem(4.0))
        .child(div().flex_1().min_w(px(0.0)).child(cmd_el))
        .child(actions);

    // Bottom metadata strip: Local/Remote badge, exit status pill, duration, CWD, relative time
    let mut meta_row = div()
        .w_full()
        .min_w(px(0.0))
        .overflow_hidden()
        .flex()
        .flex_row()
        .items_center()
        .gap(ui_rem(4.0));

    if is_local_history_record(rec) {
        let local_label: SharedString = if rec.shell.trim().is_empty() {
            labels.local_badge.clone()
        } else {
            SharedString::from(format!("{} · {}", labels.local_badge, rec.shell.trim()))
        };
        meta_row = meta_row.child(
            Badge::new(local_label, ct)
                .tone(Tone::Neutral)
                .icon(IconName::Terminal)
                .max_width(120.0)
                .size(ControlSize::Xs),
        );
    } else {
        let remote_label = format!("{} · {}", labels.remote_badge, rec.host.trim());
        meta_row = meta_row.child(
            Badge::new(remote_label, ct)
                .tone(Tone::Accent)
                .icon(IconName::Server)
                .max_width(150.0)
                .size(ControlSize::Xs),
        );
    }

    if let Some(code) = rec.exit_code {
        let (code_label, tone) = if code == 0 {
            ("0".to_string(), Tone::Success)
        } else {
            (code.to_string(), Tone::Danger)
        };
        meta_row = meta_row.child(Badge::new(code_label, ct).tone(tone).size(ControlSize::Xs));
    }

    if let Some(dur) = rec.duration_ms {
        meta_row = meta_row.child(
            Badge::new(format_duration_ms(dur), ct)
                .tone(Tone::Neutral)
                .monospace(true)
                .size(ControlSize::Xs),
        );
    }

    if !rec.cwd.trim().is_empty() {
        meta_row = meta_row.child(
            div()
                .max_w(ui_rem(130.0))
                .min_w(px(0.0))
                .text_size(ui_rem(10.0))
                .font_family(mono)
                .text_color(ct.text_muted)
                .whitespace_nowrap()
                .truncate()
                .child(rec.cwd.clone()),
        );
    }

    let age = format_relative_age(rec.timestamp_ms, now_ms, locale);
    meta_row = meta_row.child(
        div()
            .text_size(ui_rem(10.0))
            .text_color(ct.text_muted)
            .whitespace_nowrap()
            .child(age),
    );

    let click_sink = Rc::clone(sink);
    let dbl_cmd = rec.command.clone();
    let row = div()
        .id(ElementId::from(("history-panel-row", record_id)))
        .w_full()
        .min_w(px(0.0))
        .px(ui_rem(density.scale_custom_pad(7.0, 5.0)))
        .py(ui_rem(density.scale_custom_pad(6.0, 4.0)))
        .rounded(ui_rem(ct.radius_sm))
        .bg(row_bg)
        .border_1()
        .border_color(row_border)
        .cursor_pointer()
        .flex()
        .flex_col()
        .gap(ui_rem(3.0))
        .child(top_row)
        .child(meta_row)
        .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
            cx.stop_propagation();
            click_sink(
                ACTIONS.message(HistoryPanelMessage::SelectIndex(idx)),
                window,
                cx,
            );
            if ev.click_count >= 2
                && has_session
                && let Some(sid) = active_session_id
            {
                click_sink(
                    ACTIONS.message(HistoryPanelMessage::InsertCommand {
                        session_id: sid,
                        command: dbl_cmd.clone(),
                    }),
                    window,
                    cx,
                );
            }
        });

    if is_selected {
        row.into_any_element()
    } else {
        let hover_bg = ct.elevated;
        row.hover(move |s| s.bg(hover_bg)).into_any_element()
    }
}
