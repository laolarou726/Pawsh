//! Ctrl+R Pawsh Command History fuzzy search modal (Z5) and Clear History confirmation modal.
//!
//! Design highlights:
//! - Bilingual `en` + `zh-CN`, `DensityMetrics`, `ui_rem`, 1.0x/1.5x, Comfortable/Compact,
//!   and accessible contrast across all 4 High-Contrast themes (`pawsh-hc-dark`, `pawsh-hc-light`,
//!   `pawsh-hc-amber`, `pawsh-hc-desert`).
//! - Live multi-token fuzzy search with UTF-8/CJK-safe `StyledText` match highlighting.
//! - Filter chips: **This directory**, **This host**, **Failed only**, and **Date** (`All` /
//!   `Today` / `Last 7 days` / `Last 30 days`).
//! - Detail preview strip showing full command, cwd, host, shell, exit code badge, duration,
//!   and relative + UTC timestamp.
//! - Actions: `Enter` inserts without executing, `Alt+Enter` routes through the env-isolation
//!   command guard before executing, `Delete` removes a single entry, `Esc` closes cleanly.

use crate::i18n::WorkbenchKey;
use crate::workbench::a11y::{
    A11Y_NODE_CLEAR_HISTORY_CANCEL, A11Y_NODE_CLEAR_HISTORY_CONFIRM, A11Y_NODE_HISTORY_CLOSE,
    A11Y_NODE_HISTORY_DELETE, A11Y_NODE_HISTORY_INPUT, A11Y_NODE_HISTORY_INSERT,
    A11Y_NODE_HISTORY_LIST, A11Y_NODE_HISTORY_RUN,
};
use gpui_kit::{
    AnyElement, ElementId, FontWeight, HighlightStyle, InteractiveElement, IntoElement,
    ListSizingBehavior, MouseButton, ParentElement, ScrollStrategy, SharedString,
    StatefulInteractiveElement, Styled, StyledText, Window, div, px,
};
use pawsh_components::{
    Badge, Button, ButtonVariant, Card, Chip, ControlSize, EmptyState, IconButton, Modal,
    TextEditState, TextInput, Tone, VirtualList, VirtualScrollHandle,
};
use pawsh_core::history::{format_relative_time_en, format_relative_time_zh_cn};
use pawsh_core::{
    HistoryDateFilter, HistoryFilter, HistoryMatch, HistoryRecord, HistoryService, I18nSnapshot,
    Locale, PaneId, SessionId, format_duration_ms, format_epoch_utc_date, format_epoch_utc_hm,
    unix_epoch_ms,
};
use pawsh_motion::{MotionPolicy, PresencePhase, SmoothScrollExt};
use pawsh_plugin_api::{CommandExecutionContext, CommandInterceptDecision, HookFlags, PluginHost};
use pawsh_ui::a11y::A11yNodeId;
use pawsh_ui::icons::IconName;
use pawsh_ui::{I18nUiExt, ResolvedTheme, ViewportScaleMetrics, ui_rem};
use std::rc::Rc;

/// Maximum results loaded into the virtualized Ctrl+R modal list.
pub const MAX_HISTORY_OVERLAY_RESULTS: usize = 1_000;

/// Live state for the Ctrl+R Pawsh Command History fuzzy search modal.
#[derive(Clone, Debug)]
pub struct HistorySearchOverlayState {
    pub query: TextEditState,
    pub active_session_id: Option<SessionId>,
    pub active_pane_id: Option<PaneId>,
    pub active_cwd: Option<String>,
    pub active_host: Option<String>,
    pub filter_cwd_only: bool,
    pub filter_host_only: bool,
    pub filter_failed_only: bool,
    pub filter_date: HistoryDateFilter,
    pub results: Vec<HistoryMatch>,
    results_rc: Rc<[HistoryMatch]>,
    pub selected: usize,
    pub last_history_rev: u64,
    pub scroll_handle: VirtualScrollHandle,
}

impl Default for HistorySearchOverlayState {
    fn default() -> Self {
        Self {
            query: TextEditState::default(),
            active_session_id: None,
            active_pane_id: None,
            active_cwd: None,
            active_host: None,
            filter_cwd_only: false,
            filter_host_only: false,
            filter_failed_only: false,
            filter_date: HistoryDateFilter::All,
            results: Vec::new(),
            results_rc: Rc::from([]),
            selected: 0,
            last_history_rev: 0,
            scroll_handle: VirtualScrollHandle::new(),
        }
    }
}

impl HistorySearchOverlayState {
    /// Initializes a fresh Ctrl+R overlay bound to the active pane's session/cwd/host context.
    #[must_use]
    pub fn open_for_pane(
        session_id: Option<SessionId>,
        pane_id: Option<PaneId>,
        cwd: Option<String>,
        host: Option<String>,
        initial_query: Option<String>,
    ) -> Self {
        let mut st = Self {
            query: initial_query.map_or_else(TextEditState::default, TextEditState::new),
            active_session_id: session_id,
            active_pane_id: pane_id,
            active_cwd: cwd.filter(|s| !s.trim().is_empty()),
            active_host: host.filter(|s| !s.trim().is_empty()),
            ..Self::default()
        };
        st.query.select_all();
        st
    }

    /// Builds the active [`HistoryFilter`] for `now_ms`.
    #[must_use]
    pub fn build_filter(&self, now_ms: i64) -> HistoryFilter {
        HistoryFilter {
            cwd: self
                .filter_cwd_only
                .then(|| self.active_cwd.clone())
                .flatten(),
            host: self
                .filter_host_only
                .then(|| self.active_host.clone())
                .flatten(),
            failed_only: self.filter_failed_only,
            date: self.filter_date,
            now_ms,
        }
    }

    /// Recomputes `self.results` from `service` (in-memory, zero disk I/O) and clamps `selected`.
    pub fn refresh_results(&mut self, service: &HistoryService, now_ms: i64) {
        let prev_selected_id = self.selected_record().map(|r| r.id);
        let filter = self.build_filter(now_ms);
        self.results = service.search(self.query.text(), &filter, MAX_HISTORY_OVERLAY_RESULTS);
        self.results_rc = Rc::from(self.results.as_slice());
        self.last_history_rev = service.revision();
        if self.results.is_empty() {
            self.selected = 0;
            self.scroll_handle.scroll_to_top();
        } else if let Some(prev_id) = prev_selected_id
            && let Some(pos) = self.results.iter().position(|m| m.record.id == prev_id)
        {
            self.selected = pos;
            self.scroll_handle
                .scroll_to_item(self.selected, ScrollStrategy::Nearest);
        } else {
            self.selected = self.selected.min(self.results.len() - 1);
            self.scroll_handle
                .scroll_to_item(self.selected, ScrollStrategy::Nearest);
        }
    }

    /// Returns a cheap O(1) `Rc` view of `self.results` for virtualized row rendering.
    fn shared_results(&self) -> Rc<[HistoryMatch]> {
        if self.results_rc.len() == self.results.len()
            && self.results_rc.first().map(|m| m.record.id)
                == self.results.first().map(|m| m.record.id)
            && self.results_rc.last().map(|m| m.record.id)
                == self.results.last().map(|m| m.record.id)
        {
            Rc::clone(&self.results_rc)
        } else {
            Rc::from(self.results.as_slice())
        }
    }

    /// Returns the currently selected [`HistoryRecord`], if any.
    #[inline]
    #[must_use]
    pub fn selected_record(&self) -> Option<&HistoryRecord> {
        self.results.get(self.selected).map(|m| &m.record)
    }

    /// Moves selection up/down cleanly with wrap-around and keeps the selected row scrolled into view.
    pub fn move_selection(&mut self, delta: isize) {
        let len = self.results.len();
        if len == 0 {
            self.selected = 0;
            return;
        }
        let len_i = isize::try_from(len).unwrap_or(isize::MAX);
        let cur_i = isize::try_from(self.selected).unwrap_or(0);
        let next = (cur_i + delta).rem_euclid(len_i);
        self.selected = usize::try_from(next).unwrap_or(0);
        self.scroll_handle
            .scroll_to_item(self.selected, ScrollStrategy::Nearest);
    }
}

/// Interactive actions emitted by the Ctrl+R fuzzy history search modal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HistoryOverlayAction {
    Close,
    SetQuerySelection {
        anchor: Option<usize>,
        cursor: usize,
    },
    ClearQuery,
    ToggleThisDir,
    ToggleThisHost,
    ToggleFailedOnly,
    SetDateFilter(HistoryDateFilter),
    SelectIndex(usize),
    /// Insert selected command into active prompt without executing (`Enter`).
    InsertSelected,
    /// Execute selected command immediately, routed through env-isolation guard (`Alt+Enter`).
    RunSelected,
    /// Delete the currently selected record from history.
    DeleteSelected,
    /// Delete a specific record by `id` from history.
    DeleteById(u64),
}

pub type HistoryOverlayCallback = Rc<dyn Fn(HistoryOverlayAction, &mut Window, &mut gpui_kit::App)>;

/// Interactive actions emitted by the Clear Command History confirmation modal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClearHistoryConfirmAction {
    Cancel,
    Confirm,
}

pub type ClearHistoryConfirmCallback =
    Rc<dyn Fn(ClearHistoryConfirmAction, &mut Window, &mut gpui_kit::App)>;

/// Evaluates whether executing `ctx` via `Alt+Enter` in Ctrl+R must be confirmed or blocked
/// by active env-isolation / command-intercept plugins.
///
/// Guarantees Ctrl+R `Alt+Enter` NEVER bypasses PROD/STAGING dangerous-command safety rules!
#[must_use]
pub fn evaluate_history_alt_enter_guard(
    plugin_host: &PluginHost,
    ctx: &CommandExecutionContext,
) -> CommandInterceptDecision {
    if !plugin_host
        .hook_mask()
        .is_active(HookFlags::ON_COMMAND_INTERCEPT)
    {
        return CommandInterceptDecision::Allow;
    }
    plugin_host.evaluate_command_intercept(ctx)
}

/// Formats a compact UTC timestamp (`YYYY-MM-DD HH:MM UTC`) for the detail preview strip.
#[must_use]
pub fn format_utc_datetime_compact(timestamp_ms: i64) -> String {
    let secs = u64::try_from(timestamp_ms.max(0) / 1_000).unwrap_or(0);
    format!(
        "{} {} UTC",
        format_epoch_utc_date(secs),
        format_epoch_utc_hm(secs)
    )
}

/// Formats a relative age label according to `locale`.
#[must_use]
pub fn format_relative_age(timestamp_ms: i64, now_ms: i64, locale: Locale) -> String {
    match locale {
        Locale::ZhCn => format_relative_time_zh_cn(timestamp_ms, now_ms),
        _ => format_relative_time_en(timestamp_ms, now_ms),
    }
}

fn date_filter_key(filter: HistoryDateFilter) -> WorkbenchKey {
    match filter {
        HistoryDateFilter::All => WorkbenchKey::HistoryFilterDateAll,
        HistoryDateFilter::Today => WorkbenchKey::HistoryFilterDateToday,
        HistoryDateFilter::Last7Days => WorkbenchKey::HistoryFilterDate7d,
        HistoryDateFilter::Last30Days => WorkbenchKey::HistoryFilterDate30d,
    }
}

/// Borrowed render context passed into [`render_history_search_overlay`].
pub struct HistoryOverlayRenderProps<'a> {
    pub state: &'a HistorySearchOverlayState,
    pub focused_a11y_node: Option<A11yNodeId>,
    pub viewport_size: gpui_kit::Size<gpui_kit::Pixels>,
    pub presence: (PresencePhase, f32),
    pub i18n: &'a I18nSnapshot,
    pub theme: &'a ResolvedTheme,
    pub motion: MotionPolicy,
}

/// Renders the Ctrl+R Pawsh Command History fuzzy search modal.
pub fn render_history_search_overlay(
    props: &HistoryOverlayRenderProps<'_>,
    on_action: &HistoryOverlayCallback,
) -> AnyElement {
    let state = props.state;
    let focused_a11y_node = props.focused_a11y_node;
    let viewport_size = props.viewport_size;
    let (phase, progress) = props.presence;
    let i18n = props.i18n;
    let theme = props.theme;
    let motion = props.motion;
    if !phase.is_mounted() {
        return div().into_any_element();
    }

    let ct = &theme.components;
    let dm = &ct.metrics;
    let exiting = phase.is_exiting();
    let locale = i18n.locale();
    let now_ms = i64::try_from(unix_epoch_ms()).unwrap_or(i64::MAX);
    let vp_metrics = ViewportScaleMetrics::new(viewport_size, pawsh_ui::UiScale::new(ct.ui_scale));
    let list_max_h = f32::from(vp_metrics.clamp_height_px(220.0, 108.0, 240.0, 260.0, 24.0));

    let mono_family = if cfg!(target_os = "macos") {
        "Menlo"
    } else if cfg!(target_os = "windows") {
        "Consolas"
    } else {
        "monospace"
    };

    // 1. Search query bar + match count badge
    let sel_cb = Rc::clone(on_action);
    let clr_cb = Rc::clone(on_action);
    let search_placeholder = i18n.msg_shared(WorkbenchKey::HistoryOverlayPlaceholder);
    let query_focused =
        focused_a11y_node.is_none() || focused_a11y_node == Some(A11Y_NODE_HISTORY_INPUT);
    let mut query_input = TextInput::from_state("history-search-query-input", &state.query, ct)
        .placeholder(search_placeholder.clone())
        .a11y_label(search_placeholder)
        .focused(query_focused)
        .focus_ring(focused_a11y_node == Some(A11Y_NODE_HISTORY_INPUT))
        .monospace(true)
        .motion(motion)
        .on_selection_change(move |anchor, cursor, window, cx| {
            sel_cb(
                HistoryOverlayAction::SetQuerySelection { anchor, cursor },
                window,
                cx,
            );
        });
    if !state.query.is_empty() {
        query_input = query_input.on_clear(move |window, cx| {
            clr_cb(HistoryOverlayAction::ClearQuery, window, cx);
        });
    }

    let search_row = div()
        .w_full()
        .min_w(px(0.0))
        .flex()
        .flex_row()
        .items_center()
        .gap(ui_rem(8.0))
        .child(div().flex_1().min_w(px(0.0)).child(query_input))
        .child(
            div().flex_shrink_0().child(
                Badge::new(
                    i18n.fmt_shared(WorkbenchKey::history_overlay_match_count(
                        state.results.len(),
                    )),
                    ct,
                )
                .tone(Tone::Neutral)
                .size(ControlSize::Xs),
            ),
        );

    // 2. Filter chip strip (This directory, This host, Failed only, Date filter)
    let dir_cb = Rc::clone(on_action);
    let host_cb = Rc::clone(on_action);
    let failed_cb = Rc::clone(on_action);

    let has_cwd = state.active_cwd.is_some();
    let has_host = state.active_host.is_some();

    let mut filter_row = div()
        .w_full()
        .min_w(px(0.0))
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(ui_rem(dm.input_gap))
        .child(
            Chip::new(
                "history-filter-this-dir",
                i18n.msg_shared(WorkbenchKey::HistoryFilterThisDir),
                ct,
            )
            .icon(IconName::Folder)
            .size(ControlSize::Xs)
            .active(state.filter_cwd_only && has_cwd)
            .disabled(!has_cwd || exiting)
            .motion(motion)
            .on_click(move |window, cx| {
                dir_cb(HistoryOverlayAction::ToggleThisDir, window, cx);
            }),
        )
        .child(
            Chip::new(
                "history-filter-this-host",
                i18n.msg_shared(WorkbenchKey::HistoryFilterThisHost),
                ct,
            )
            .icon(IconName::Server)
            .size(ControlSize::Xs)
            .active(state.filter_host_only && has_host)
            .disabled(!has_host || exiting)
            .motion(motion)
            .on_click(move |window, cx| {
                host_cb(HistoryOverlayAction::ToggleThisHost, window, cx);
            }),
        )
        .child(
            Chip::new(
                "history-filter-failed-only",
                i18n.msg_shared(WorkbenchKey::HistoryFilterFailedOnly),
                ct,
            )
            .icon(IconName::AlertCircle)
            .size(ControlSize::Xs)
            .active(state.filter_failed_only)
            .disabled(exiting)
            .motion(motion)
            .on_click(move |window, cx| {
                failed_cb(HistoryOverlayAction::ToggleFailedOnly, window, cx);
            }),
        );

    for (idx, date_opt) in HistoryDateFilter::ALL.into_iter().enumerate() {
        let date_cb = Rc::clone(on_action);
        filter_row = filter_row.child(
            Chip::new(
                ("history-filter-date", idx),
                i18n.msg_shared(date_filter_key(date_opt)),
                ct,
            )
            .size(ControlSize::Xs)
            .active(state.filter_date == date_opt)
            .disabled(exiting)
            .motion(motion)
            .on_click(move |window, cx| {
                date_cb(HistoryOverlayAction::SetDateFilter(date_opt), window, cx);
            }),
        );
    }

    // 3. Scrollable ranked results list
    let list_focused = focused_a11y_node == Some(A11Y_NODE_HISTORY_LIST);
    let list_border = if list_focused {
        ct.accent
    } else if ct.high_contrast {
        ct.border_overlay
    } else {
        ct.border_subtle
    };

    let results_list: AnyElement = if state.results.is_empty() {
        div()
            .w_full()
            .min_h(ui_rem(112.0))
            .rounded(ui_rem(ct.radius_sm))
            .border_1()
            .border_color(list_border)
            .bg(ct.surface)
            .flex()
            .items_center()
            .justify_center()
            .p(ui_rem(dm.card_pad))
            .child(
                EmptyState::new(i18n.msg_shared(WorkbenchKey::HistoryEmptyTitle), ct)
                    .description(i18n.msg_shared(WorkbenchKey::HistoryEmptySubtitle))
                    .icon(IconName::History)
                    .motion(motion),
            )
            .into_any_element()
    } else {
        let results_rc = state.shared_results();
        let item_count = results_rc.len();
        let selected_idx = state.selected;
        let ct_copy = *ct;
        let row_pad_x = dm.row_pad_x;
        let row_pad_y = dm.row_pad_y.min(6.0);
        let del_tooltip = i18n.msg_shared(WorkbenchKey::HistoryActionDelete);
        let cb_for_rows = Rc::clone(on_action);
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

        let list = VirtualList::uniform_measured_item(
            "history-results-scroll",
            item_count,
            move |idx, _, _| {
                let Some(item) = results_rc.get(idx) else {
                    return div().into_any_element();
                };
                let ct = &ct_copy;
                let is_selected = idx == selected_idx;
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
                } else {
                    ct.border_subtle.alpha(0.0)
                };

                let single_line_cmd = item.record.command.replace(['\r', '\n'], " ⏎ ");
                let cmd_text_el: AnyElement = if item.match_ranges.is_empty()
                    || single_line_cmd.len() != item.record.command.len()
                {
                    div()
                        .w_full()
                        .min_w(px(0.0))
                        .truncate()
                        .font_family(mono_family)
                        .text_size(ui_rem(12.0))
                        .text_color(ct.text)
                        .child(single_line_cmd)
                        .into_any_element()
                } else {
                    let highlights: Vec<_> = item
                        .match_ranges
                        .iter()
                        .filter(|r| {
                            r.start < r.end
                                && r.end <= item.record.command.len()
                                && item.record.command.is_char_boundary(r.start)
                                && item.record.command.is_char_boundary(r.end)
                        })
                        .map(|r| (r.clone(), hl_style))
                        .collect();
                    div()
                        .w_full()
                        .min_w(px(0.0))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .font_family(mono_family)
                        .text_size(ui_rem(12.0))
                        .text_color(ct.text)
                        .child(
                            StyledText::new(item.record.command.clone())
                                .with_highlights(highlights),
                        )
                        .into_any_element()
                };

                let age = format_relative_age(item.record.timestamp_ms, now_ms, locale);
                let sel_row_cb = Rc::clone(&cb_for_rows);
                let del_row_cb = Rc::clone(&cb_for_rows);
                let record_id = item.record.id;

                let mut meta_badges = div()
                    .flex_shrink_0()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(ui_rem(5.0));

                if let Some(code) = item.record.exit_code {
                    if code == 0 {
                        meta_badges = meta_badges.child(
                            Badge::new("0", ct)
                                .tone(Tone::Success)
                                .size(ControlSize::Xs),
                        );
                    } else {
                        meta_badges = meta_badges.child(
                            Badge::new(format!("{code}"), ct)
                                .tone(Tone::Danger)
                                .size(ControlSize::Xs),
                        );
                    }
                }

                meta_badges = meta_badges
                    .child(
                        div()
                            .text_size(ui_rem(10.5))
                            .text_color(ct.text_muted)
                            .whitespace_nowrap()
                            .child(age),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(
                                IconButton::new(
                                    ("history-row-del", record_id),
                                    IconName::Trash,
                                    ct,
                                )
                                .size(ControlSize::Xs)
                                .variant(ButtonVariant::Ghost)
                                .danger_hover(true)
                                .tooltip(del_tooltip.clone())
                                .a11y_label(del_tooltip.clone())
                                .disabled(exiting)
                                .motion(motion)
                                .on_click(move |window, cx| {
                                    cx.stop_propagation();
                                    del_row_cb(
                                        HistoryOverlayAction::DeleteById(record_id),
                                        window,
                                        cx,
                                    );
                                }),
                            ),
                    );

                let row = div()
                    .id(ElementId::from(("history-result-row", record_id)))
                    .w_full()
                    .min_w(px(0.0))
                    .px(ui_rem(row_pad_x))
                    .py(ui_rem(row_pad_y))
                    .rounded(px(ct.radius_xs))
                    .bg(row_bg)
                    .border_1()
                    .border_color(row_border)
                    .cursor_pointer()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(ui_rem(8.0))
                    .child(div().flex_1().min_w(px(0.0)).child(cmd_text_el))
                    .child(meta_badges)
                    .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
                        cx.stop_propagation();
                        sel_row_cb(HistoryOverlayAction::SelectIndex(idx), window, cx);
                        if ev.click_count >= 2 {
                            sel_row_cb(HistoryOverlayAction::InsertSelected, window, cx);
                        }
                    });

                if is_selected || exiting {
                    row.into_any_element()
                } else {
                    let hover_bg = ct.elevated;
                    row.hover(move |s| s.bg(hover_bg)).into_any_element()
                }
            },
        )
        .row_gap(ui_rem(2.0))
        .sizing_behavior(ListSizingBehavior::Infer)
        .motion(motion)
        .track_scroll(&state.scroll_handle)
        .w_full()
        .min_w(ui_rem(0.0))
        .max_h(px(list_max_h))
        .rounded(ui_rem(ct.radius_sm))
        .border_1()
        .border_color(list_border)
        .bg(ct.surface)
        .p(ui_rem(4.0));

        // Wrap `ListSizingBehavior::Infer` + `max_h(...)` VirtualList so Taffy never
        // inflates phantom blank height between the history list and detail strip.
        div()
            .w_full()
            .min_w(ui_rem(0.0))
            .child(list)
            .into_any_element()
    };

    // 4. Detail preview strip for selected record (full command, cwd, host, shell, exit badge,
    //    duration, relative & UTC timestamp)
    let detail_strip: AnyElement = if let Some(rec) = state.selected_record() {
        let (exit_label, exit_tone): (SharedString, Tone) = match rec.exit_code {
            Some(0) => (
                i18n.msg_shared(WorkbenchKey::HistoryDetailExitOk),
                Tone::Success,
            ),
            Some(code) => (
                i18n.fmt_shared(WorkbenchKey::history_detail_exit_code(code)),
                Tone::Danger,
            ),
            None => (
                i18n.msg_shared(WorkbenchKey::HistoryDetailExitUnknown),
                Tone::Neutral,
            ),
        };
        let rel_time = format_relative_age(rec.timestamp_ms, now_ms, locale);
        let utc_time = format_utc_datetime_compact(rec.timestamp_ms);

        let mut meta_row = div()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(ui_rem(6.0))
            .child(
                Badge::new(exit_label, ct)
                    .tone(exit_tone)
                    .size(ControlSize::Xs),
            );

        if let Some(dur) = rec.duration_ms {
            meta_row = meta_row.child(
                Badge::new(format_duration_ms(dur), ct)
                    .tone(Tone::Neutral)
                    .monospace(true)
                    .size(ControlSize::Xs),
            );
        }
        if !rec.shell.is_empty() {
            meta_row = meta_row.child(
                Badge::new(rec.shell.clone(), ct)
                    .tone(Tone::Neutral)
                    .icon(IconName::Terminal)
                    .size(ControlSize::Xs),
            );
        }
        if !rec.host.is_empty() {
            meta_row = meta_row.child(
                Badge::new(rec.host.clone(), ct)
                    .tone(Tone::Neutral)
                    .icon(IconName::Server)
                    .max_width(180.0)
                    .size(ControlSize::Xs),
            );
        }
        if !rec.cwd.is_empty() {
            meta_row = meta_row.child(
                Badge::new(rec.cwd.clone(), ct)
                    .tone(Tone::Neutral)
                    .icon(IconName::Folder)
                    .monospace(true)
                    .max_width(240.0)
                    .size(ControlSize::Xs),
            );
        }
        meta_row = meta_row.child(
            div()
                .text_size(ui_rem(10.5))
                .text_color(ct.text_muted)
                .child(format!("{rel_time} · {utc_time}")),
        );

        Card::new(ct)
            .padding(dm.card_pad.min(10.0))
            .motion(motion)
            .child(
                div()
                    .w_full()
                    .min_w(px(0.0))
                    .flex()
                    .flex_col()
                    .gap(ui_rem(6.0))
                    .child(
                        div()
                            .text_size(ui_rem(10.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(ct.text_muted)
                            .child(i18n.msg_shared(WorkbenchKey::HistoryDetailCommand)),
                    )
                    .child(
                        div()
                            .id("history-detail-cmd-scroll")
                            .w_full()
                            .min_w(px(0.0))
                            .max_h(ui_rem(76.0))
                            .overflow_y_scroll()
                            .overflow_x_scroll()
                            .px(ui_rem(8.0))
                            .py(ui_rem(6.0))
                            .rounded(px(ct.radius_xs))
                            .bg(theme.term_bg)
                            .border_1()
                            .border_color(ct.border_subtle)
                            .font_family(mono_family)
                            .text_size(ui_rem(11.5))
                            .text_color(theme.term_fg)
                            .child(rec.command.clone())
                            .smooth_scroll(),
                    )
                    .child(meta_row),
            )
            .into_any_element()
    } else {
        div().into_any_element()
    };

    // 5. Footer action buttons (Delete, Close, Insert, Run)
    let has_selection = state.selected_record().is_some();
    let del_cb = Rc::clone(on_action);
    let close_cb = Rc::clone(on_action);
    let ins_cb = Rc::clone(on_action);
    let run_cb = Rc::clone(on_action);
    let dismiss_cb = Rc::clone(on_action);

    let del_label = i18n.msg_shared(WorkbenchKey::HistoryActionDelete);
    let close_label = i18n.msg_shared(WorkbenchKey::HistoryActionClose);
    let ins_label = i18n.msg_shared(WorkbenchKey::HistoryActionInsert);
    let run_label = i18n.msg_shared(WorkbenchKey::HistoryActionRun);

    let footer = div()
        .w_full()
        .min_w(px(0.0))
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(ui_rem(8.0))
        .child(
            div().flex_shrink_0().child(
                Button::new("history-delete-selected-btn", del_label.clone(), ct)
                    .variant(ButtonVariant::Ghost)
                    .size(ControlSize::Sm)
                    .icon(IconName::Trash)
                    .a11y_label(del_label)
                    .focus_ring(focused_a11y_node == Some(A11Y_NODE_HISTORY_DELETE))
                    .disabled(!has_selection || exiting)
                    .motion(motion)
                    .on_click(move |window, cx| {
                        del_cb(HistoryOverlayAction::DeleteSelected, window, cx);
                    }),
            ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(ui_rem(8.0))
                .child(
                    div().flex_shrink_0().child(
                        Button::new("history-close-btn", close_label.clone(), ct)
                            .variant(ButtonVariant::Secondary)
                            .size(ControlSize::Sm)
                            .a11y_label(close_label)
                            .focus_ring(focused_a11y_node == Some(A11Y_NODE_HISTORY_CLOSE))
                            .disabled(exiting)
                            .motion(motion)
                            .on_click(move |window, cx| {
                                close_cb(HistoryOverlayAction::Close, window, cx);
                            }),
                    ),
                )
                .child(
                    div().flex_shrink_0().child(
                        Button::new("history-run-btn", run_label.clone(), ct)
                            .variant(ButtonVariant::Secondary)
                            .size(ControlSize::Sm)
                            .icon(IconName::Play)
                            .a11y_label(run_label)
                            .focus_ring(focused_a11y_node == Some(A11Y_NODE_HISTORY_RUN))
                            .disabled(!has_selection || exiting)
                            .motion(motion)
                            .on_click(move |window, cx| {
                                run_cb(HistoryOverlayAction::RunSelected, window, cx);
                            }),
                    ),
                )
                .child(
                    div().flex_shrink_0().child(
                        Button::new("history-insert-btn", ins_label.clone(), ct)
                            .variant(ButtonVariant::Primary)
                            .size(ControlSize::Sm)
                            .icon(IconName::CornerDownLeft)
                            .a11y_label(ins_label)
                            .focus_ring(focused_a11y_node == Some(A11Y_NODE_HISTORY_INSERT))
                            .disabled(!has_selection || exiting)
                            .motion(motion)
                            .on_click(move |window, cx| {
                                ins_cb(HistoryOverlayAction::InsertSelected, window, cx);
                            }),
                    ),
                ),
        );

    let body = div()
        .w_full()
        .min_w(px(0.0))
        .flex()
        .flex_col()
        .gap(ui_rem(dm.card_pad.min(10.0)))
        .child(search_row)
        .child(filter_row)
        .child(results_list)
        .child(detail_strip);

    let title = i18n.msg_shared(WorkbenchKey::HistoryOverlayTitle);
    let modal = Modal::new("pawsh-history-search-modal", ct)
        .width(680.0)
        .max_height(560.0)
        .scrollable(true)
        .title(title.clone())
        .a11y_label(title)
        .icon(IconName::History)
        .close_icon(IconName::Close)
        .presence(phase, progress)
        .motion(motion)
        .on_dismiss(move |window, cx| {
            dismiss_cb(HistoryOverlayAction::Close, window, cx);
        })
        .footer(footer)
        .child(body);

    let mut layer = div()
        .id("pawsh-history-search-layer")
        .absolute()
        .inset_0()
        .child(modal);
    if !exiting {
        layer = layer.on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation());
    }
    layer.into_any_element()
}

/// Renders the bilingual Clear Command History confirmation modal shared by Preferences and
/// Command Palette.
pub fn render_clear_history_confirm_modal(
    focused_a11y_node: Option<A11yNodeId>,
    presence: (PresencePhase, f32),
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    on_action: &ClearHistoryConfirmCallback,
) -> AnyElement {
    let (phase, progress) = presence;
    if !phase.is_mounted() {
        return div().into_any_element();
    }

    let ct = &theme.components;
    let exiting = phase.is_exiting();
    let cancel_cb = Rc::clone(on_action);
    let confirm_cb = Rc::clone(on_action);
    let dismiss_cb = Rc::clone(on_action);

    let cancel_label = i18n.msg_shared(WorkbenchKey::HistoryClearCancel);
    let confirm_label = i18n.msg_shared(WorkbenchKey::HistoryClearConfirm);

    let footer = div()
        .w_full()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .justify_end()
        .gap(ui_rem(8.0))
        .child(
            div().flex_shrink_0().child(
                Button::new("clear-history-cancel-btn", cancel_label.clone(), ct)
                    .variant(ButtonVariant::Secondary)
                    .size(ControlSize::Sm)
                    .a11y_label(cancel_label)
                    .focus_ring(focused_a11y_node == Some(A11Y_NODE_CLEAR_HISTORY_CANCEL))
                    .disabled(exiting)
                    .motion(motion)
                    .on_click(move |window, cx| {
                        cancel_cb(ClearHistoryConfirmAction::Cancel, window, cx);
                    }),
            ),
        )
        .child(
            div().flex_shrink_0().child(
                Button::new("clear-history-confirm-btn", confirm_label.clone(), ct)
                    .variant(ButtonVariant::Danger)
                    .size(ControlSize::Sm)
                    .icon(IconName::Trash)
                    .a11y_label(confirm_label)
                    .focus_ring(focused_a11y_node == Some(A11Y_NODE_CLEAR_HISTORY_CONFIRM))
                    .disabled(exiting)
                    .motion(motion)
                    .on_click(move |window, cx| {
                        confirm_cb(ClearHistoryConfirmAction::Confirm, window, cx);
                    }),
            ),
        );

    let title = i18n.msg_shared(WorkbenchKey::HistoryClearTitle);
    let modal = Modal::new("pawsh-clear-history-confirm-modal", ct)
        .width(440.0)
        .max_height(280.0)
        .scrollable(true)
        .title(title.clone())
        .a11y_label(title)
        .icon(IconName::Trash)
        .close_icon(IconName::Close)
        .presence(phase, progress)
        .motion(motion)
        .on_dismiss(move |window, cx| {
            dismiss_cb(ClearHistoryConfirmAction::Cancel, window, cx);
        })
        .footer(footer)
        .child(
            div()
                .w_full()
                .min_w(px(0.0))
                .text_size(ui_rem(12.5))
                .text_color(ct.text)
                .child(i18n.msg_shared(WorkbenchKey::HistoryClearBody)),
        );

    let mut layer = div()
        .id("pawsh-clear-history-confirm-layer")
        .absolute()
        .inset_0()
        .child(modal);
    if !exiting {
        layer = layer.on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation());
    }
    layer.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::HistoryRecord;

    #[test]
    fn history_overlay_state_filters_navigates_and_formats_metadata() {
        let now_ms = 1_700_000_000_000i64;
        let svc = HistoryService::in_memory_seeded(vec![
            HistoryRecord {
                id: 1,
                command: "kubectl get pods -n prod".to_string(),
                cwd: "/srv/k8s".to_string(),
                host: "prod-bastion".to_string(),
                shell: "bash".to_string(),
                exit_code: Some(0),
                duration_ms: Some(120),
                timestamp_ms: now_ms - 5_000,
            },
            HistoryRecord {
                id: 2,
                command: "kubectl delete pod api-0".to_string(),
                cwd: "/srv/k8s".to_string(),
                host: "prod-bastion".to_string(),
                shell: "bash".to_string(),
                exit_code: Some(1),
                duration_ms: Some(45),
                timestamp_ms: now_ms - 86_400_000 * 3,
            },
            HistoryRecord {
                id: 3,
                command: "cargo test --workspace".to_string(),
                cwd: "/work/pawsh".to_string(),
                host: "local".to_string(),
                shell: "zsh".to_string(),
                exit_code: Some(0),
                duration_ms: Some(3_400),
                timestamp_ms: now_ms - 86_400_000 * 40,
            },
        ]);

        let mut overlay = HistorySearchOverlayState::open_for_pane(
            Some(SessionId::new()),
            Some(PaneId::new()),
            Some("/srv/k8s".to_string()),
            Some("prod-bastion".to_string()),
            None,
        );
        overlay.refresh_results(&svc, now_ms);
        assert_eq!(overlay.results.len(), 3);
        assert_eq!(overlay.selected_record().expect("rec 0").id, 1);

        overlay.move_selection(1);
        assert_eq!(overlay.selected_record().expect("rec 1").id, 2);
        overlay.move_selection(-2);
        assert_eq!(overlay.selected_record().expect("wrap to last").id, 3);

        // Toggle "This directory" + "Failed only"
        overlay.filter_cwd_only = true;
        overlay.filter_failed_only = true;
        overlay.refresh_results(&svc, now_ms);
        assert_eq!(overlay.results.len(), 1);
        assert_eq!(overlay.selected_record().expect("failed k8s").id, 2);

        // Toggle "This host" + Date = Today
        overlay.filter_failed_only = false;
        overlay.filter_host_only = true;
        overlay.filter_date = HistoryDateFilter::Today;
        overlay.refresh_results(&svc, now_ms);
        assert_eq!(overlay.results.len(), 1);
        assert_eq!(overlay.selected_record().expect("today k8s").id, 1);

        assert!(format_utc_datetime_compact(now_ms).ends_with("UTC"));
        assert_eq!(
            format_relative_age(now_ms - 5_000, now_ms, Locale::En),
            "just now"
        );
        assert_eq!(
            format_relative_age(now_ms - 5_000, now_ms, Locale::ZhCn),
            "刚刚"
        );
    }

    #[cfg(feature = "plugin-env-isolation")]
    #[test]
    fn alt_enter_history_execution_routes_through_env_isolation_command_guard() {
        let mut host = PluginHost::new();
        let (domain, _ui) = pawsh_plugin_env_isolation::create_plugin();
        host.register(domain).expect("register env-isolation");
        let cfg_dir =
            std::env::temp_dir().join(format!("pawsh-history-guard-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&cfg_dir);
        let plugins_cfg = pawsh_config::PluginsConfig::default();
        host.activate_configured(&plugins_cfg, &cfg_dir);

        let sid = SessionId::new();
        let pid = PaneId::new();

        // Dangerous command in PROD MUST trigger env-isolation Confirm/Block (never Allow!)
        let prod_ctx = CommandExecutionContext {
            session_id: sid,
            pane_id: Some(pid),
            command: "rm -rf /var/data".to_string(),
            cwd: Some("/srv".to_string()),
            transport_id: "ssh".to_string(),
            session_label: "prod-web-01".to_string(),
            env_tag: Some("prod".to_string()),
            from_paste: false,
        };
        let prod_decision = evaluate_history_alt_enter_guard(&host, &prod_ctx);
        assert!(
            !matches!(prod_decision, CommandInterceptDecision::Allow),
            "PROD dangerous command via Ctrl+R Alt+Enter must be intercepted, got: {prod_decision:?}"
        );

        // Safe command in PROD is allowed cleanly
        let safe_ctx = CommandExecutionContext {
            command: "ls -la".to_string(),
            ..prod_ctx
        };
        let safe_decision = evaluate_history_alt_enter_guard(&host, &safe_ctx);
        assert_eq!(safe_decision, CommandInterceptDecision::Allow);

        let _ = std::fs::remove_dir_all(&cfg_dir);
    }

    #[test]
    fn history_overlay_virtual_scroll_caches_rc_and_handles_1000_results() {
        let now_ms = 1_750_000_000_000_i64;
        let seeded: Vec<HistoryRecord> = (0..1_200_u64)
            .map(|i| HistoryRecord {
                id: i + 1,
                command: format!("echo item-{i:04}"),
                cwd: "/workspace".to_string(),
                host: "local".to_string(),
                shell: "zsh".to_string(),
                exit_code: Some(0),
                duration_ms: Some(12),
                timestamp_ms: now_ms - i64::try_from(i).unwrap_or(0),
            })
            .collect();
        let svc = HistoryService::in_memory_seeded(seeded);

        let mut overlay = HistorySearchOverlayState::open_for_pane(
            Some(SessionId::new()),
            Some(PaneId::new()),
            Some("/workspace".to_string()),
            Some("local".to_string()),
            None,
        );
        overlay.refresh_results(&svc, now_ms);

        assert_eq!(overlay.results.len(), MAX_HISTORY_OVERLAY_RESULTS);
        assert_eq!(overlay.results.len(), 1_000);

        let first_rc = overlay.shared_results();
        let second_rc = overlay.shared_results();
        assert!(
            Rc::ptr_eq(&first_rc, &second_rc),
            "repeated render-frame reads must share the cached Rc<Vec<HistoryMatch>> without cloning"
        );

        overlay.move_selection(250);
        assert_eq!(overlay.selected, 250);
        overlay.move_selection(-300);
        assert_eq!(overlay.selected, 950);
    }
}
