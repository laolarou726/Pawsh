//! Floating top-right per-pane search bar overlay for `pawsh.search`.

use crate::PLUGIN_ID;
use crate::i18n::SearchKey;
use crate::state::{PaneSearchSession, SearchMessage, format_match_counter};
use gpui_kit::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, div, px,
};
use pawsh_core::SessionId;
use pawsh_plugin_api::HostAction;
use pawsh_ui::components::{ButtonVariant, ControlSize, IconButton, SearchInput, TooltipView};
use pawsh_ui::motion::{lerp_hsla, with_hover_motion_cx};
use pawsh_ui::ui_rem;
use pawsh_ui::{
    AcrylicBackdrop, AcrylicSurfaceKind, HostActionSink, IconName, WhenExt, WorkspaceRenderView,
};
use std::rc::Rc;

/// Renders the compact floating search bar anchored to the top-right corner of a terminal pane.
pub fn render_search_bar(
    session_id: SessionId,
    session: &PaneSearchSession,
    pane_width_px: f32,
    right_inset_px: f32,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let comp = &theme.components;
    let motion = view.effective_motion();

    let (anchor, cursor) = (session.input.selection_anchor(), session.input.cursor());
    let has_error = session
        .last_snapshot
        .as_ref()
        .is_some_and(|s| s.error.is_some());

    let focus_sink = Rc::clone(sink);
    let sel_sink = Rc::clone(sink);
    let clear_sink = Rc::clone(sink);

    let search_input = SearchInput::new(
        ("pawsh-search-input", session_id.as_u64()),
        session.input.text().to_string(),
        IconName::Search,
        comp,
    )
    .selection(anchor, cursor)
    .placeholder(view.msg(SearchKey::BarPlaceholder))
    .clear_icon(IconName::Close)
    .clear_tooltip(view.msg(SearchKey::BarClear))
    .focused(session.input_focused)
    .size(ControlSize::Sm)
    .motion(motion)
    .on_focus(move |window, cx| {
        focus_sink(
            HostAction::plugin_message(PLUGIN_ID, SearchMessage::FocusInput(session_id)),
            window,
            cx,
        );
    })
    .on_selection_change(move |a, c, window, cx| {
        sel_sink(
            HostAction::plugin_message(
                PLUGIN_ID,
                SearchMessage::SetInputSelection {
                    session_id,
                    anchor: a,
                    cursor: c,
                },
            ),
            window,
            cx,
        );
    })
    .on_clear(move |window, cx| {
        clear_sink(
            HostAction::plugin_message(PLUGIN_ID, SearchMessage::ClearQuery(session_id)),
            window,
            cx,
        );
    });

    // Status badge: regex error / searching / "3 / 128" / "No results".
    let (status_text, status_color) = if let Some(snap) = &session.last_snapshot {
        if snap.error.is_some() {
            (view.msg(SearchKey::BarRegexError), comp.danger)
        } else if snap.matches.is_empty() && !session.input.is_empty() {
            (view.msg(SearchKey::BarNoResults), comp.warning)
        } else if !snap.matches.is_empty() {
            (
                SharedString::from(format_match_counter(
                    snap.active_index,
                    snap.matches.len(),
                    snap.capped,
                )),
                theme.text_muted,
            )
        } else {
            (SharedString::new_static(""), theme.text_muted)
        }
    } else if session.searching {
        (view.msg(SearchKey::BarSearching), theme.text_muted)
    } else {
        (SharedString::new_static(""), theme.text_muted)
    };

    let has_matches = session
        .last_snapshot
        .as_ref()
        .is_some_and(|s| !s.matches.is_empty());

    let case_btn = render_option_toggle(
        ("search-opt-case", session_id.as_u64()),
        "Aa",
        session.case_sensitive,
        view.msg(SearchKey::BarCaseTooltip),
        theme,
        motion,
        Rc::clone(sink),
        SearchMessage::ToggleCase(session_id),
    );
    let word_btn = render_option_toggle(
        ("search-opt-word", session_id.as_u64()),
        "\\b",
        session.whole_word,
        view.msg(SearchKey::BarWordTooltip),
        theme,
        motion,
        Rc::clone(sink),
        SearchMessage::ToggleWholeWord(session_id),
    );
    let regex_btn = render_option_toggle(
        ("search-opt-regex", session_id.as_u64()),
        ".*",
        session.use_regex,
        view.msg(SearchKey::BarRegexTooltip),
        theme,
        motion,
        Rc::clone(sink),
        SearchMessage::ToggleRegex(session_id),
    );

    let prev_sink = Rc::clone(sink);
    let prev_btn = IconButton::new(
        ("search-prev-btn", session_id.as_u64()),
        IconName::ChevronUp,
        comp,
    )
    .variant(ButtonVariant::Ghost)
    .box_size(24.0)
    .icon_size(14.0)
    .disabled(!has_matches)
    .tooltip(view.msg(SearchKey::BarPrevTooltip))
    .motion(motion)
    .on_click(move |window, cx| {
        prev_sink(
            HostAction::plugin_message(PLUGIN_ID, SearchMessage::PrevMatch(session_id)),
            window,
            cx,
        );
    });

    let next_sink = Rc::clone(sink);
    let next_btn = IconButton::new(
        ("search-next-btn", session_id.as_u64()),
        IconName::ChevronDown,
        comp,
    )
    .variant(ButtonVariant::Ghost)
    .box_size(24.0)
    .icon_size(14.0)
    .disabled(!has_matches)
    .tooltip(view.msg(SearchKey::BarNextTooltip))
    .motion(motion)
    .on_click(move |window, cx| {
        next_sink(
            HostAction::plugin_message(PLUGIN_ID, SearchMessage::NextMatch(session_id)),
            window,
            cx,
        );
    });

    let close_sink = Rc::clone(sink);
    let close_btn = IconButton::new(
        ("search-close-btn", session_id.as_u64()),
        IconName::Close,
        comp,
    )
    .variant(ButtonVariant::Ghost)
    .box_size(24.0)
    .icon_size(14.0)
    .tooltip(view.msg(SearchKey::BarCloseTooltip))
    .motion(motion)
    .on_click(move |window, cx| {
        close_sink(
            HostAction::plugin_message(PLUGIN_ID, SearchMessage::Close(session_id)),
            window,
            cx,
        );
    });

    let border_col = if has_error {
        comp.danger
    } else {
        comp.border_overlay
    };

    let max_bar_w = if pane_width_px.is_finite() && pane_width_px > 40.0 {
        (pane_width_px - right_inset_px - 20.0).max(200.0)
    } else {
        480.0
    };
    let mut bar = div()
        .id(("pawsh-search-bar", session_id.as_u64()))
        .absolute()
        .top(ui_rem(8.0))
        .right(px(12.0 + right_inset_px))
        .max_w(px(max_bar_w))
        .px(ui_rem(8.0))
        .py(ui_rem(5.0))
        .rounded(ui_rem(8.0))
        .overflow_hidden()
        .when(!comp.acrylic_blur, |d| d.bg(theme.elevated))
        .border_1()
        .border_color(border_col)
        .shadow(comp.popover_shadow(&motion))
        .flex()
        .items_center()
        .gap(ui_rem(5.0))
        .occlude()
        .cursor_default()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        .on_scroll(|_, _, cx| cx.stop_propagation())
        .child(
            AcrylicBackdrop::new(AcrylicSurfaceKind::FloatingPopover, comp.popover_bg, comp)
                .radius(8.0),
        )
        .child(
            div()
                .flex_1()
                .min_w(ui_rem(108.0))
                .max_w(ui_rem(196.0))
                .w(ui_rem(196.0))
                .child(search_input),
        );

    if !status_text.is_empty() {
        bar = bar.child(
            div()
                .flex_shrink_0()
                .px(ui_rem(5.0))
                .text_size(ui_rem(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(status_color)
                .whitespace_nowrap()
                .child(status_text),
        );
    }

    bar.child(
        div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(ui_rem(2.0))
            .child(case_btn)
            .child(word_btn)
            .child(regex_btn),
    )
    .child(
        div()
            .flex_shrink_0()
            .w(px(1.0))
            .h(ui_rem(16.0))
            .bg(theme.divider_hairline),
    )
    .child(
        div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(ui_rem(1.0))
            .child(prev_btn)
            .child(next_btn)
            .child(close_btn),
    )
    .into_any_element()
}

#[allow(
    clippy::too_many_arguments,
    reason = "option toggle button helper accepts element id, label, state, tooltip, theme, motion, sink, and message"
)]
fn render_option_toggle(
    id: (&'static str, u64),
    label: &'static str,
    active: bool,
    tooltip_text: SharedString,
    theme: &pawsh_ui::ResolvedTheme,
    motion: pawsh_ui::MotionPolicy,
    sink: HostActionSink,
    msg: SearchMessage,
) -> AnyElement {
    let comp = &theme.components;
    let bg = if active {
        theme.accent_subtle_bg
    } else {
        gpui_kit::transparent_black()
    };
    let hover_bg = if active {
        comp.accent_subtle_hover()
    } else {
        theme.control_hover_bg
    };
    let fg = if active {
        theme.accent
    } else {
        theme.text_muted
    };
    let border = if active {
        theme.accent
    } else {
        gpui_kit::transparent_black()
    };
    let comp_copy = *comp;

    with_hover_motion_cx(id, true, move |hover_t| {
        div()
            .id("search-chip-body")
            .h(ui_rem(22.0))
            .min_w(ui_rem(24.0))
            .flex_shrink_0()
            .px(ui_rem(5.0))
            .rounded(ui_rem(4.0))
            .bg(lerp_hsla(bg, hover_bg, hover_t))
            .border_1()
            .border_color(border)
            .flex()
            .items_center()
            .justify_center()
            .text_size(ui_rem(10.5))
            .font_weight(if active {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::MEDIUM
            })
            .text_color(fg)
            .cursor_pointer()
            .tooltip(TooltipView::for_text(tooltip_text, &comp_copy, motion))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, window, cx| {
                sink(HostAction::plugin_message(PLUGIN_ID, msg), window, cx);
            })
            .child(label)
    })
    .into_any_element()
}
