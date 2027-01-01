//! iTerm2-style Captured Output ring buffer, search/filter, jump-to-scrollback actions,
//! and bottom panel UI for `TriggerAction::CaptureOutput` in `pawsh.triggers`.

use crate::PLUGIN_ID;
use crate::i18n::TriggersKey;
use crate::inline_highlight::resolve_hc_safe_style;
use crate::state::TriggersMessage;
use gpui_kit::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, div, px,
};
use jiff::Timestamp;
use pawsh_core::{CoreKey, HighlightStyle, PaneId, RgbColor, SessionId, TabId};
use pawsh_plugin_api::{HostAction, PluginActions};
use pawsh_ui::components::{
    Badge, Button, ButtonVariant, Chip, ControlSize, EmptyState, IconButton, SearchInput,
    TextEditState, Tone, TooltipView, VirtualList,
};
use pawsh_ui::ui_rem;
use pawsh_ui::{
    HostActionSink, ICON_SM, ICON_TOOLBAR, IconName, WorkspaceRenderView, contrast_fg_for,
    render_icon, rgb_to_hsla,
};
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::sync::Arc;

const ACTIONS: PluginActions = PluginActions::new(PLUGIN_ID);

/// Bounded ring-buffer capacity preventing unbounded memory growth on chatty triggers.
pub const MAX_CAPTURED_ENTRIES: usize = 500;

/// Single captured output line appended by `TriggerAction::CaptureOutput`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CapturedOutputEntry {
    pub id: u64,
    pub session_id: SessionId,
    pub pane_id: Option<PaneId>,
    pub session_label: String,
    pub rule_id: String,
    pub trigger_name: String,
    pub tag_label: String,
    pub color: Option<RgbColor>,
    pub matched_text: String,
    pub line_text: String,
    /// Monotonic scrollback absolute line reference (suitable for `ScrollSessionToAbsLine`).
    pub abs_line: Option<u64>,
    pub line_seq: u64,
    pub timestamp_ms: u64,
}

impl CapturedOutputEntry {
    /// Returns the best scrollback coordinate for jump-to-line (`abs_line` or fallback `line_seq`).
    #[inline]
    pub const fn jump_abs_line(&self) -> u64 {
        match self.abs_line {
            Some(abs) => abs,
            None => self.line_seq,
        }
    }

    pub fn formatted_time(&self) -> String {
        let ms = i64::try_from(self.timestamp_ms).unwrap_or(0);
        Timestamp::from_millisecond(ms).map_or_else(
            |_| "--:--:--".to_string(),
            |ts| ts.strftime("%H:%M:%S").to_string(),
        )
    }
}

/// Bounded ring-buffer store & panel filter state for Captured Output.
#[derive(Clone, Debug, Default)]
pub struct CapturedOutputState {
    pub panel_open: bool,
    pub entries: VecDeque<CapturedOutputEntry>,
    pub next_id: u64,
    pub search: TextEditState,
    pub search_focused: bool,
    pub active_session_only: bool,
    pub rule_filter: Option<String>,
}

impl CapturedOutputState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Appends a captured output entry, evicting the oldest entry if exceeding [`MAX_CAPTURED_ENTRIES`].
    pub fn push_bounded(&mut self, mut entry: CapturedOutputEntry) -> u64 {
        self.next_id = self.next_id.saturating_add(1);
        entry.id = self.next_id;
        let id = entry.id;
        self.entries.push_front(entry);
        while self.entries.len() > MAX_CAPTURED_ENTRIES {
            self.entries.pop_back();
        }
        id
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    pub fn forget_session(&mut self, session_id: SessionId) {
        self.entries.retain(|e| e.session_id != session_id);
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Returns entries matching current search query, optional active session filter, and optional rule filter.
    pub fn filtered_entries(&self, active_session: Option<SessionId>) -> Vec<&CapturedOutputEntry> {
        let q = self.search.text().trim().to_ascii_lowercase();
        self.entries
            .iter()
            .filter(|entry| {
                if self.active_session_only
                    && let Some(sid) = active_session
                    && entry.session_id != sid
                {
                    return false;
                }
                if let Some(ref rf) = self.rule_filter
                    && &entry.rule_id != rf
                {
                    return false;
                }
                if q.is_empty() {
                    return true;
                }
                entry.line_text.to_ascii_lowercase().contains(&q)
                    || entry.matched_text.to_ascii_lowercase().contains(&q)
                    || entry.trigger_name.to_ascii_lowercase().contains(&q)
                    || entry.tag_label.to_ascii_lowercase().contains(&q)
                    || entry.session_label.to_ascii_lowercase().contains(&q)
            })
            .collect()
    }

    /// Formats all currently visible (filtered) captured lines for clipboard Copy All.
    pub fn format_filtered_for_copy(&self, active_session: Option<SessionId>) -> String {
        let lines: Vec<String> = self
            .filtered_entries(active_session)
            .into_iter()
            .rev()
            .map(|e| {
                format!(
                    "[{}] [{}] ({}) L{}: {}",
                    e.formatted_time(),
                    e.tag_label,
                    e.session_label,
                    e.jump_abs_line(),
                    e.line_text
                )
            })
            .collect();
        if lines.is_empty() {
            return String::new();
        }
        lines.join("\n")
    }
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
    msg: TriggersMessage,
) -> impl Fn(&mut gpui_kit::Window, &mut gpui_kit::App) + 'static {
    let sink = Rc::clone(sink);
    move |window, cx| {
        sink(ACTIONS.message(msg.clone()), window, cx);
    }
}

/// Renders the compact titlebar toggle button for the Captured Output panel.
pub fn render_captured_output_titlebar_button(
    panel_open: bool,
    captured_count: usize,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let motion = view.effective_motion();
    let tip = view.msg(TriggersKey::CapturedTooltipToggle);
    let btn_box = view.chrome_metrics().titlebar_btn_box;
    let shortcut = if cfg!(target_os = "macos") {
        "⌘⌥O"
    } else {
        "Ctrl+Alt+O"
    };

    let mut holder = div()
        .relative()
        .flex_shrink_0()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(
            IconButton::new(
                "triggers-captured-titlebar-toggle",
                IconName::Flag,
                &theme.components,
            )
            .variant(ButtonVariant::Ghost)
            .box_size(btn_box)
            .icon_size(ICON_TOOLBAR)
            .active(panel_open)
            .tooltip_with_shortcut(tip, shortcut)
            .motion(motion)
            .on_click(dispatch(sink, TriggersMessage::ToggleCapturedPanel)),
        );

    if captured_count > 0 {
        let count_text = if captured_count > 99 {
            "99+".to_string()
        } else {
            captured_count.to_string()
        };
        holder = holder.child(
            div()
                .absolute()
                .top(ui_rem(1.0))
                .right(ui_rem(1.0))
                .px(ui_rem(3.5))
                .rounded(ui_rem(6.0))
                .bg(theme.accent)
                .text_color(contrast_fg_for(theme.accent))
                .text_size(ui_rem(8.5))
                .font_weight(FontWeight::BOLD)
                .child(count_text),
        );
    }

    holder.into_any_element()
}

/// Renders the iTerm2-style Captured Output bottom panel (`TerminalBarDock::Bottom`).
pub fn render_captured_output_panel(
    state: &CapturedOutputState,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let density = view.density();
    let motion = view.effective_motion();
    let active_sid = view.active_session.map(|s| s.id);
    let filtered = state.filtered_entries(active_sid);
    let vp_h = view.viewport_metrics().viewport_height_px();
    let panel_h = (vp_h * 0.30).clamp(150.0, 260.0);
    let header_pad_x = ui_rem(density.row_pad_x.min(12.0));
    let header_pad_y = ui_rem((density.row_pad_y * 0.65).clamp(4.0, 8.0));
    let row_pad_x = ui_rem((density.row_pad_x * 0.8).clamp(6.0, 10.0));
    let row_pad_y = ui_rem((density.row_pad_y * 0.5).clamp(3.0, 6.0));
    let gap_sm = ui_rem(density.input_gap.clamp(4.0, 8.0));
    let list_gap = ui_rem((density.input_gap * 0.5).clamp(2.5, 5.0));

    let sel_sink = Rc::clone(sink);
    let search_input = SearchInput::new(
        "triggers-captured-search",
        state.search.text().to_string(),
        IconName::Search,
        ct,
    )
    .selection(state.search.selection_anchor(), state.search.cursor())
    .placeholder(view.msg(TriggersKey::CapturedSearchPlaceholder))
    .clear_icon(IconName::Close)
    .focused(state.search_focused)
    .size(ControlSize::Xs)
    .motion(motion)
    .on_focus(dispatch(sink, TriggersMessage::FocusCapturedSearch(true)))
    .on_selection_change(move |anchor, cursor, window, cx| {
        sel_sink(
            ACTIONS.message(TriggersMessage::SetCapturedSearchSelection { anchor, cursor }),
            window,
            cx,
        );
    })
    .on_clear(dispatch(sink, TriggersMessage::ClearCapturedSearch));

    let header = div()
        .w_full()
        .flex_shrink_0()
        .px(header_pad_x)
        .py(header_pad_y)
        .border_b_1()
        .border_color(theme.divider_hairline)
        .flex()
        .items_center()
        .justify_between()
        .flex_wrap()
        .gap(gap_sm)
        .child(
            div()
                .flex()
                .items_center()
                .gap(gap_sm)
                .child(render_icon(IconName::Flag, ICON_SM, theme.accent))
                .child(
                    div()
                        .text_size(ui_rem(12.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(ct.text)
                        .child(view.msg(TriggersKey::CapturedPanelTitle)),
                )
                .child(
                    div()
                        .text_size(ui_rem(11.0))
                        .text_color(theme.text_muted)
                        .child(filtered.len().to_string()),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .flex_wrap()
                .gap(gap_sm)
                .child(div().w(ui_rem(180.0)).child(search_input))
                .child(
                    Chip::new(
                        "triggers-captured-session-filter",
                        view.msg(TriggersKey::CapturedCurrentSession),
                        ct,
                    )
                    .active(state.active_session_only)
                    .bordered(true)
                    .size(ControlSize::Xs)
                    .motion(motion)
                    .on_click(dispatch(sink, TriggersMessage::ToggleCapturedSessionFilter)),
                )
                .child(
                    Button::new(
                        "triggers-captured-copy-all",
                        view.msg(TriggersKey::CapturedCopyAll),
                        ct,
                    )
                    .variant(ButtonVariant::Ghost)
                    .size(ControlSize::Xs)
                    .icon(IconName::Copy)
                    .disabled(filtered.is_empty())
                    .motion(motion)
                    .on_click(dispatch(sink, TriggersMessage::CopyAllCaptured(active_sid))),
                )
                .child(
                    Button::new(
                        "triggers-captured-clear",
                        view.msg(TriggersKey::CapturedClear),
                        ct,
                    )
                    .variant(ButtonVariant::Ghost)
                    .size(ControlSize::Xs)
                    .icon(IconName::Trash)
                    .disabled(state.entries.is_empty())
                    .motion(motion)
                    .on_click(dispatch(sink, TriggersMessage::ClearCaptured)),
                )
                .child(
                    IconButton::new("triggers-captured-close", IconName::Close, ct)
                        .variant(ButtonVariant::Ghost)
                        .size(ControlSize::Xs)
                        .icon_size(12.0)
                        .tooltip(view.msg(CoreKey::CommonClose))
                        .motion(motion)
                        .on_click(dispatch(sink, TriggersMessage::CloseCapturedPanel)),
                ),
        );

    let list_el: AnyElement = if filtered.is_empty() {
        div()
            .id("triggers-captured-list")
            .flex_1()
            .min_h(ui_rem(0.0))
            .w_full()
            .px(row_pad_x)
            .py(header_pad_y)
            .flex()
            .items_center()
            .justify_center()
            .child(
                EmptyState::new(view.msg(TriggersKey::CapturedEmpty), ct)
                    .icon(IconName::Flag)
                    .motion(motion),
            )
            .into_any_element()
    } else {
        let entries_rc: Rc<[CapturedOutputEntry]> =
            filtered.into_iter().cloned().collect::<Vec<_>>().into();
        let row_count = entries_rc.len();
        let session_tabs: Rc<HashMap<SessionId, (TabId, PaneId)>> = Rc::new(
            view.all_sessions
                .iter()
                .map(|s| (s.session_id, (s.tab_id, s.pane_id)))
                .collect(),
        );
        let theme_arc = Arc::clone(view.theme);
        let density_copy = *density;
        let jump_tip = view.msg(TriggersKey::CapturedJumpTooltip);
        let copy_tip = view.msg(TriggersKey::CapturedCopyLine);
        let sink_rc = Rc::clone(sink);

        VirtualList::uniform_measured_item("triggers-captured-list", row_count, move |idx, _, _| {
            let Some(entry) = entries_rc.get(idx) else {
                return div().into_any_element();
            };
            let theme = theme_arc.as_ref();
            let ct = &theme.components;
            let sid = entry.session_id;
            let abs_line = entry.jump_abs_line();
            let line_for_copy = entry.line_text.clone();
            let matching_tab = session_tabs.get(&sid).copied();
            let jump_sink = Rc::clone(&sink_rc);
            let copy_sink = Rc::clone(&sink_rc);

            let tag_pill = if let Some(rgb) = entry.color {
                let (bg, fg) = if theme.palette.high_contrast {
                    let safe = resolve_hc_safe_style(
                        HighlightStyle {
                            fg: None,
                            bg: Some(rgb),
                            bold: true,
                            italic: false,
                            underline: false,
                        },
                        &theme.palette,
                    );
                    let safe_bg = rgb_to_hsla(safe.bg.unwrap_or(rgb), 1.0);
                    let safe_fg = safe
                        .fg
                        .map_or_else(|| contrast_fg_for(safe_bg), |c| rgb_to_hsla(c, 1.0));
                    (safe_bg, safe_fg)
                } else {
                    let bg = rgb_to_hsla(rgb, 1.0);
                    (bg, contrast_fg_for(bg))
                };
                div()
                    .flex_shrink_0()
                    .max_w(ui_rem(110.0))
                    .truncate()
                    .px(ui_rem(5.0))
                    .py(ui_rem(1.0))
                    .rounded(ui_rem(density_copy.radius_xs))
                    .bg(bg)
                    .text_color(fg)
                    .text_size(ui_rem(9.5))
                    .font_weight(FontWeight::BOLD)
                    .child(entry.tag_label.clone())
                    .into_any_element()
            } else {
                Badge::new(entry.tag_label.clone(), ct)
                    .tone(Tone::Accent)
                    .size(ControlSize::Xs)
                    .into_any_element()
            };

            div()
                .id(("triggers-cap-row", idx))
                .w_full()
                .px(row_pad_x)
                .py(row_pad_y)
                .rounded(ui_rem(density_copy.radius_sm))
                .bg(ct.elevated)
                .border_1()
                .border_color(ct.border_subtle)
                .flex()
                .items_center()
                .gap(gap_sm)
                .cursor_pointer()
                .tooltip(TooltipView::for_text(jump_tip.clone(), ct, motion))
                .on_click(move |_, window, cx| {
                    if let Some((tab_id, pane_id)) = matching_tab {
                        jump_sink(HostAction::FocusSession { tab_id, pane_id }, window, cx);
                    }
                    jump_sink(
                        HostAction::ScrollSessionToAbsLine {
                            session_id: sid,
                            abs_line,
                        },
                        window,
                        cx,
                    );
                })
                .child(tag_pill)
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(ui_rem(10.0))
                        .text_color(theme.text_muted)
                        .child(entry.formatted_time()),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .max_w(ui_rem(90.0))
                        .truncate()
                        .text_size(ui_rem(10.0))
                        .text_color(theme.text_muted)
                        .child(entry.session_label.clone()),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .font_family(platform_mono_font())
                        .text_size(ui_rem(10.0))
                        .text_color(theme.text_muted)
                        .child(format!("L{abs_line}")),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .font_family(platform_mono_font())
                        .text_size(ui_rem(11.0))
                        .text_color(ct.text)
                        .whitespace_nowrap()
                        .truncate()
                        .child(entry.line_text.clone()),
                )
                .child(
                    IconButton::new(
                        SharedString::from(format!("triggers-cap-copy-{idx}")),
                        IconName::Copy,
                        ct,
                    )
                    .variant(ButtonVariant::Ghost)
                    .size(ControlSize::Xs)
                    .icon_size(11.0)
                    .tooltip(copy_tip.clone())
                    .motion(motion)
                    .on_click(move |window, cx| {
                        copy_sink(
                            HostAction::WriteClipboard(line_for_copy.clone()),
                            window,
                            cx,
                        );
                    }),
                )
                .into_any_element()
        })
        .row_gap(list_gap)
        .motion(motion)
        .flex_1()
        .min_h(ui_rem(0.0))
        .w_full()
        .px(row_pad_x)
        .py(header_pad_y)
        .into_any_element()
    };

    div()
        .id("triggers-captured-output-panel")
        .w_full()
        .h(px(panel_h))
        .bg(theme.sidebar_bg)
        .border_t_1()
        .border_color(theme.divider_hairline)
        .flex()
        .flex_col()
        .child(header)
        .child(list_el)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_entry(sid: SessionId, rule: &str, line: &str, abs_line: u64) -> CapturedOutputEntry {
        CapturedOutputEntry {
            id: 0,
            session_id: sid,
            pane_id: None,
            session_label: "prod-api".to_string(),
            rule_id: rule.to_string(),
            trigger_name: "Build Errors".to_string(),
            tag_label: "ERR".to_string(),
            color: Some(RgbColor::new(239, 68, 68)),
            matched_text: "ERROR".to_string(),
            line_text: line.to_string(),
            abs_line: Some(abs_line),
            line_seq: abs_line,
            timestamp_ms: 1_735_000_000_000,
        }
    }

    #[test]
    fn captured_output_ring_buffer_bounds_filters_and_preserves_jump_metadata() {
        let mut store = CapturedOutputState::new();
        let s1 = SessionId::new();
        let s2 = SessionId::new();

        for i in 0..(MAX_CAPTURED_ENTRIES + 25) {
            let sid = if i % 2 == 0 { s1 } else { s2 };
            store.push_bounded(sample_entry(
                sid,
                "r.err",
                &format!("ERROR line #{i}"),
                u64::try_from(i + 100).unwrap_or(0),
            ));
        }

        // Ring buffer strictly bounded to MAX_CAPTURED_ENTRIES (oldest evicted)
        assert_eq!(store.len(), MAX_CAPTURED_ENTRIES);
        assert_eq!(
            store.entries.front().unwrap().jump_abs_line(),
            u64::try_from(MAX_CAPTURED_ENTRIES + 24 + 100).unwrap_or(0)
        );

        // Search filter matches text cleanly
        store.search.set_text("#520".to_string());
        let hits = store.filtered_entries(Some(s1));
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].jump_abs_line(), 620);

        // Session filter isolates active session
        store.search.clear();
        store.active_session_only = true;
        let s1_only = store.filtered_entries(Some(s1));
        assert!(s1_only.iter().all(|e| e.session_id == s1));

        // Copy all produces chronological lines
        let copied = store.format_filtered_for_copy(Some(s1));
        assert!(copied.contains("L620:"));

        store.clear();
        assert!(store.is_empty());
    }
}
