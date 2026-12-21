//! Floating top-right per-pane search bar overlay for `pawsh.search`.

use crate::PLUGIN_ID;
use crate::state::{PaneSearchSession, SearchMessage, format_match_counter};
use gpui::{
    AnyElement, AppContext, FontWeight, InteractiveElement, IntoElement, MouseButton,
    ParentElement, StatefulInteractiveElement, Styled, div, px,
};
use pawsh_core::SessionId;
use pawsh_plugin_api::HostAction;
use pawsh_ui::components::{ButtonVariant, ControlSize, IconButton, SearchInput};
use pawsh_ui::{HostActionSink, IconName, WorkspaceRenderView, overlay_shadow};
use std::rc::Rc;

/// Renders the compact floating search bar anchored to the top-right corner of a terminal pane.
pub fn render_search_bar(
    session_id: SessionId,
    session: &PaneSearchSession,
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
    .placeholder(view.t("search.bar.placeholder").into_owned())
    .clear_icon(IconName::Close)
    .clear_tooltip(view.t("search.bar.clear").into_owned())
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
            (
                view.t("search.bar.regex_error").into_owned(),
                comp.danger,
            )
        } else if snap.matches.is_empty() && !session.input.is_empty() {
            (
                view.t("search.bar.no_results").into_owned(),
                comp.warning,
            )
        } else if !snap.matches.is_empty() {
            (
                format_match_counter(snap.active_index, snap.matches.len(), snap.capped),
                theme.text_muted,
            )
        } else {
            (String::new(), theme.text_muted)
        }
    } else if session.searching {
        (
            view.t("search.bar.searching").into_owned(),
            theme.text_muted,
        )
    } else {
        (String::new(), theme.text_muted)
    };

    let has_matches = session
        .last_snapshot
        .as_ref()
        .is_some_and(|s| !s.matches.is_empty());

    let case_btn = render_option_toggle(
        ("search-opt-case", session_id.as_u64()),
        "Aa",
        session.case_sensitive,
        view.t("search.bar.case_tooltip").into_owned(),
        theme,
        Rc::clone(sink),
        SearchMessage::ToggleCase(session_id),
    );
    let word_btn = render_option_toggle(
        ("search-opt-word", session_id.as_u64()),
        "\\b",
        session.whole_word,
        view.t("search.bar.word_tooltip").into_owned(),
        theme,
        Rc::clone(sink),
        SearchMessage::ToggleWholeWord(session_id),
    );
    let regex_btn = render_option_toggle(
        ("search-opt-regex", session_id.as_u64()),
        ".*",
        session.use_regex,
        view.t("search.bar.regex_tooltip").into_owned(),
        theme,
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
    .tooltip(view.t("search.bar.prev_tooltip").into_owned())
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
    .tooltip(view.t("search.bar.next_tooltip").into_owned())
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
    .tooltip(view.t("search.bar.close_tooltip").into_owned())
    .motion(motion)
    .on_click(move |window, cx| {
        close_sink(
            HostAction::plugin_message(PLUGIN_ID, SearchMessage::Close(session_id)),
            window,
            cx,
        );
    });

    let border_col = if has_error { comp.danger } else { theme.border };

    let mut bar = div()
        .id(("pawsh-search-bar", session_id.as_u64()))
        .absolute()
        .top(px(8.0))
        .right(px(12.0 + right_inset_px))
        .px(px(8.0))
        .py(px(5.0))
        .rounded(px(8.0))
        .bg(theme.elevated)
        .border_1()
        .border_color(border_col)
        .shadow(overlay_shadow(theme))
        .flex()
        .items_center()
        .gap(px(5.0))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        .on_scroll(|_, _, cx| cx.stop_propagation())
        .child(div().w(px(196.0)).child(search_input));

    if !status_text.is_empty() {
        bar = bar.child(
            div()
                .px(px(5.0))
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(status_color)
                .whitespace_nowrap()
                .child(status_text),
        );
    }

    bar.child(
        div()
            .flex()
            .items_center()
            .gap(px(2.0))
            .child(case_btn)
            .child(word_btn)
            .child(regex_btn),
    )
    .child(div().w(px(1.0)).h(px(16.0)).bg(theme.divider_hairline))
    .child(
        div()
            .flex()
            .items_center()
            .gap(px(1.0))
            .child(prev_btn)
            .child(next_btn)
            .child(close_btn),
    )
    .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_option_toggle(
    id: (&'static str, u64),
    label: &'static str,
    active: bool,
    tooltip_text: String,
    theme: &pawsh_ui::ResolvedTheme,
    sink: HostActionSink,
    msg: SearchMessage,
) -> AnyElement {
    let comp = &theme.components;
    let bg = if active {
        theme.accent_subtle_bg
    } else {
        gpui::transparent_black()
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
        gpui::transparent_black()
    };
    let tip_bg = theme.elevated;
    let tip_border = theme.border;
    let tip_fg = theme.text;

    div()
        .id(id)
        .h(px(22.0))
        .min_w(px(24.0))
        .px(px(5.0))
        .rounded(px(4.0))
        .bg(bg)
        .border_1()
        .border_color(border)
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(10.5))
        .font_weight(if active {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .text_color(fg)
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg))
        .tooltip(move |_, cx| {
            let text = tooltip_text.clone();
            cx.new(|_| SearchTooltip {
                text,
                bg: tip_bg,
                border: tip_border,
                fg: tip_fg,
            })
            .into()
        })
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |_, window, cx| {
            sink(HostAction::plugin_message(PLUGIN_ID, msg), window, cx);
        })
        .child(label)
        .into_any_element()
}

struct SearchTooltip {
    text: String,
    bg: gpui::Hsla,
    border: gpui::Hsla,
    fg: gpui::Hsla,
}

impl gpui::Render for SearchTooltip {
    fn render(&mut self, _window: &mut gpui::Window, _cx: &mut gpui::Context<Self>) -> impl IntoElement {
        div()
            .px(px(7.0))
            .py(px(4.0))
            .rounded(px(5.0))
            .bg(self.bg)
            .border_1()
            .border_color(self.border)
            .text_size(px(11.0))
            .text_color(self.fg)
            .child(self.text.clone())
    }
}
