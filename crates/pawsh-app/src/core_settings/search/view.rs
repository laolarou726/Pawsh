use crate::i18n::AppSettingsKey;
use gpui_kit::{
    AnyElement, Bounds, ElementId, FontWeight, HighlightStyle, Hsla, InteractiveElement,
    IntoElement, ParentElement, Pixels, ScrollHandle, ScrollStrategy, SharedString,
    StatefulInteractiveElement, Styled, StyledText, canvas, div, point, px,
};
use pawsh_components::{
    Badge, Button, ButtonVariant, Card, Chip, ControlSize, EmptyState, Icon, IconButton,
    IconSource, Tone, VirtualList,
};
use pawsh_core::I18nSnapshot;
use pawsh_motion::{MotionPolicy, lerp_hsla, with_hover_motion};
use pawsh_ui::I18nUiExt;
use pawsh_ui::icons::{ICON_INLINE, ICON_SM, IconName};
use pawsh_ui::theme_runtime::ResolvedTheme;
use pawsh_ui::ui_rem;
use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use super::matcher::compute_highlight_ranges;
use super::{
    CoreSettingsSearchAction, CoreSettingsSearchCallback, CoreSettingsSearchUiState,
    SettingsHighlightTarget, SettingsSearchJumpTarget, SettingsSearchKind, SettingsSearchResults,
    SettingsSearchScope,
};

#[allow(
    clippy::too_many_arguments,
    reason = "highlighted text renderer receives text, tokens, colors, font size, and weight"
)]
fn render_highlighted_text(
    text: SharedString,
    tokens: &[String],
    base_color: Hsla,
    highlight_fg: Hsla,
    highlight_bg: Hsla,
    font_size_px: f32,
    weight: FontWeight,
) -> AnyElement {
    let ranges = compute_highlight_ranges(text.as_ref(), tokens);
    if ranges.is_empty() {
        return div()
            .min_w(ui_rem(0.0))
            .text_size(ui_rem(font_size_px))
            .font_weight(weight)
            .text_color(base_color)
            .whitespace_nowrap()
            .truncate()
            .child(text)
            .into_any_element();
    }
    let style = HighlightStyle {
        color: Some(highlight_fg),
        background_color: Some(highlight_bg),
        font_weight: Some(FontWeight::SEMIBOLD),
        ..HighlightStyle::default()
    };
    let highlights: Vec<(Range<usize>, HighlightStyle)> =
        ranges.into_iter().map(|r| (r, style)).collect();
    div()
        .min_w(ui_rem(0.0))
        .text_size(ui_rem(font_size_px))
        .font_weight(weight)
        .text_color(base_color)
        .whitespace_nowrap()
        .truncate()
        .child(StyledText::new(text).with_highlights(highlights))
        .into_any_element()
}

/// Renders the full global Preferences search results pane with a pinned non-scrolling header
/// and direct-child result rows so GPUI's `ScrollHandle::scroll_to_item` tracks keyboard
/// navigation accurately.
#[allow(
    clippy::too_many_arguments,
    reason = "results pane renderer threads search state, results, padding, i18n, theme, motion, and callback"
)]
pub fn render_settings_search_pane(
    search_ui: &CoreSettingsSearchUiState,
    results: &SettingsSearchResults,
    content_px: f32,
    content_max_width: f32,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreSettingsSearchCallback,
) -> AnyElement {
    let ct = &theme.components;

    let heading = i18n.fmt_shared(AppSettingsKey::settings_search_results_heading(
        results.total_all,
        results.query.as_str(),
    ));

    let mut header_inner = div()
        .w_full()
        .max_w(ui_rem(content_max_width))
        .mx_auto()
        .flex()
        .flex_col()
        .gap(ui_rem(8.0))
        .child(
            div()
                .w_full()
                .min_w(ui_rem(0.0))
                .text_size(ui_rem(14.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text)
                .whitespace_nowrap()
                .truncate()
                .child(heading),
        );

    let non_empty_scopes = [
        results.count_settings > 0,
        results.count_keybindings > 0,
        results.count_plugins > 0,
    ]
    .into_iter()
    .filter(|&b| b)
    .count();

    if non_empty_scopes >= 2 {
        let mut scope_bar = div()
            .w_full()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(ui_rem(5.0));
        for scope in SettingsSearchScope::ALL {
            let cnt = results.scope_count(scope);
            if scope != SettingsSearchScope::All && cnt == 0 {
                continue;
            }
            let cb = Rc::clone(on_action);
            scope_bar = scope_bar.child(
                Chip::new(
                    SharedString::from(format!("settings-search-scope-{}", scope.slug())),
                    format!("{} ({cnt})", i18n.msg(scope.label_key())),
                    ct,
                )
                .active(search_ui.scope == scope)
                .bordered(true)
                .tone(Tone::Accent)
                .size(ControlSize::Xs)
                .motion(*motion)
                .on_click(move |window, cx| {
                    cb(CoreSettingsSearchAction::SetScope(scope), window, cx);
                }),
            );
        }
        header_inner = header_inner.child(scope_bar);
    }

    let pinned_header = div()
        .w_full()
        .flex_shrink_0()
        .px(ui_rem(content_px))
        .pt(ui_rem(16.0))
        .pb(ui_rem(10.0))
        .border_b_1()
        .border_color(theme.divider_hairline)
        .child(header_inner);

    if results.displayed.is_empty() {
        let clear_cb = Rc::clone(on_action);
        return div()
            .relative()
            .flex_1()
            .min_w(ui_rem(0.0))
            .h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(pinned_header)
            .child(
                div()
                    .flex_1()
                    .min_h(ui_rem(0.0))
                    .w_full()
                    .px(ui_rem(content_px))
                    .py(ui_rem(16.0))
                    .child(
                        div()
                            .w_full()
                            .max_w(ui_rem(content_max_width))
                            .mx_auto()
                            .child(
                                Card::new(ct).padding(16.0).motion(*motion).child(
                                    EmptyState::new(
                                        i18n.msg_shared(AppSettingsKey::SettingsSearchEmptyTitle),
                                        ct,
                                    )
                                    .description(
                                        i18n.msg_shared(AppSettingsKey::SettingsSearchEmptyDesc),
                                    )
                                    .icon(IconName::Search)
                                    .action(
                                        i18n.msg_shared(AppSettingsKey::SettingsSearchResetBtn),
                                        move |window, cx| {
                                            clear_cb(
                                                CoreSettingsSearchAction::ClearSearch,
                                                window,
                                                cx,
                                            );
                                        },
                                    )
                                    .motion(*motion),
                                ),
                            ),
                    ),
            )
            .into_any_element();
    }

    if search_ui.results_scroll_dirty.take() {
        search_ui.results_scroll.scroll_to_item(
            search_ui.selected_index.min(results.displayed.len() - 1),
            ScrollStrategy::Nearest,
        );
    }

    let results_arc = search_ui
        .cached_results()
        .filter(|cached| {
            cached.index_generation == results.index_generation
                && cached.query == results.query
                && cached.scope == results.scope
        })
        .unwrap_or_else(|| Arc::new(results.clone()));

    let selected_index = search_ui.selected_index;
    let item_count = results_arc.displayed.len();
    let card_h = if ct.metrics.row_pad_y <= 5.0 {
        60.0
    } else {
        66.0
    };
    let row_outer_h = card_h + 5.0;
    let i18n_owned = i18n.clone();
    let theme_rc = Rc::new(theme.clone());
    let motion_copy = *motion;
    let on_action_rc = Rc::clone(on_action);

    let vlist = VirtualList::uniform(
        "settings-search-vlist",
        item_count,
        ui_rem(row_outer_h),
        move |range, _w, _cx| {
            let ct = &theme_rc.components;
            let highlight_bg = theme_rc.accent.alpha(if ct.is_light { 0.20 } else { 0.26 });
            let tokens = &results_arc.tokens;
            let mut out = Vec::with_capacity(range.len());

            for idx in range {
                let Some(item) = results_arc.displayed.get(idx) else {
                    continue;
                };
                let selected = idx == selected_index;
                let jump = item.jump_target();
                let cb_click = Rc::clone(&on_action_rc);
                let icon_src = item
                    .tab_icon
                    .clone()
                    .unwrap_or_else(|| IconSource::from(IconName::Search));

                let mut breadcrumb = item.tab_label.to_string();
                if let Some(ref sec) = item.section_label
                    && !sec.eq_ignore_ascii_case(item.tab_label.as_ref())
                    && !sec.eq_ignore_ascii_case(item.title.as_ref())
                {
                    breadcrumb.push_str(" › ");
                    breadcrumb.push_str(sec.as_ref());
                }

                let subtitle_el: Option<AnyElement> =
                    if let Some(ref snippet) = item.matched_snippet {
                        Some(
                            div()
                                .w_full()
                                .min_w(ui_rem(0.0))
                                .flex()
                                .items_center()
                                .gap(ui_rem(4.0))
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .text_size(ui_rem(10.5))
                                        .text_color(theme_rc.text_muted.alpha(0.80))
                                        .child(i18n_owned.msg_shared(
                                            AppSettingsKey::SettingsSearchMatchedPrefix,
                                        )),
                                )
                                .child(div().flex_1().min_w(ui_rem(0.0)).child(
                                    render_highlighted_text(
                                        snippet.clone(),
                                        tokens,
                                        theme_rc.text_muted,
                                        theme_rc.accent,
                                        highlight_bg,
                                        10.5,
                                        FontWeight::NORMAL,
                                    ),
                                ))
                                .into_any_element(),
                        )
                    } else {
                        item.description.as_ref().map(|desc| {
                            render_highlighted_text(
                                desc.clone(),
                                tokens,
                                theme_rc.text_muted,
                                theme_rc.accent,
                                highlight_bg,
                                10.5,
                                FontWeight::NORMAL,
                            )
                        })
                    };

                let base_bg = if selected {
                    theme_rc.accent_subtle_bg
                } else {
                    theme_rc.control_bg
                };
                let hover_bg = if selected {
                    theme_rc.accent_subtle_bg
                } else {
                    theme_rc.control_hover_bg
                };
                let base_border = if selected {
                    theme_rc.accent.alpha(0.55)
                } else {
                    theme_rc.subtle_border
                };
                let hover_border = if selected {
                    theme_rc.accent.alpha(0.75)
                } else {
                    theme_rc.overlay_border
                };

                let badge_el = item.badge_text.as_ref().map(|b| {
                    Badge::new(b.clone(), ct)
                        .tone(item.badge_tone)
                        .bordered(item.kind == SettingsSearchKind::Keybinding)
                        .monospace(item.kind == SettingsSearchKind::Keybinding)
                        .size(ControlSize::Xs)
                });
                let title_el = render_highlighted_text(
                    item.title.clone(),
                    tokens,
                    theme_rc.text,
                    theme_rc.accent,
                    highlight_bg,
                    12.5,
                    FontWeight::MEDIUM,
                );
                let breadcrumb_el = render_highlighted_text(
                    SharedString::from(breadcrumb),
                    tokens,
                    theme_rc.text_muted.alpha(0.82),
                    theme_rc.accent,
                    highlight_bg,
                    10.5,
                    FontWeight::NORMAL,
                );
                let icon_color = if selected {
                    theme_rc.accent
                } else {
                    theme_rc.text_muted
                };
                let chevron_color = if selected {
                    theme_rc.accent
                } else {
                    theme_rc.text_muted.alpha(0.55)
                };
                let icon_bg = if selected {
                    theme_rc.accent.alpha(0.16)
                } else {
                    theme_rc.pill_bg
                };

                let radius_md = ct.radius_md;
                let radius_sm = ct.radius_sm;
                let card_px = ct.metrics.row_pad_x;
                let card = with_hover_motion(
                    ElementId::from(("settings-search-hit-hover", idx)),
                    true,
                    &motion_copy,
                    move |hover_t| {
                        let mut row = div()
                            .id(ElementId::from(("settings-search-hit", idx)))
                            .w_full()
                            .h(ui_rem(card_h))
                            .min_w(ui_rem(0.0))
                            .px(ui_rem(card_px))
                            .rounded(ui_rem(radius_md))
                            .bg(lerp_hsla(base_bg, hover_bg, hover_t))
                            .border_1()
                            .border_color(lerp_hsla(base_border, hover_border, hover_t))
                            .overflow_hidden()
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .gap(ui_rem(10.0))
                            .on_click(move |_, window, cx| {
                                cb_click(
                                    CoreSettingsSearchAction::ActivateResult(jump.clone()),
                                    window,
                                    cx,
                                );
                            })
                            .child(
                                div()
                                    .w(ui_rem(26.0))
                                    .h(ui_rem(26.0))
                                    .flex_shrink_0()
                                    .rounded(ui_rem(radius_sm))
                                    .bg(icon_bg)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(Icon::new(icon_src, ICON_INLINE, icon_color)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(ui_rem(0.0))
                                    .flex()
                                    .flex_col()
                                    .justify_center()
                                    .gap(ui_rem(1.5))
                                    .child(title_el)
                                    .child(breadcrumb_el)
                                    .children(subtitle_el),
                            );

                        if let Some(badge) = badge_el {
                            row = row.child(div().flex_shrink_0().child(badge));
                        }
                        row.child(div().flex_shrink_0().child(Icon::new(
                            IconName::ChevronRight,
                            ICON_SM,
                            chevron_color,
                        )))
                    },
                );

                out.push(
                    div()
                        .w_full()
                        .h(ui_rem(row_outer_h))
                        .pb(ui_rem(5.0))
                        .px(ui_rem(content_px))
                        .child(
                            div()
                                .w_full()
                                .max_w(ui_rem(content_max_width))
                                .mx_auto()
                                .child(card),
                        ),
                );
            }
            out
        },
    )
    .motion(*motion)
    .track_scroll(&search_ui.results_scroll)
    .flex_1()
    .min_h(px(0.0))
    .w_full()
    .py(ui_rem(8.0));

    let mut footer_inner = div()
        .w_full()
        .max_w(ui_rem(content_max_width))
        .mx_auto()
        .flex()
        .items_center()
        .justify_between()
        .gap(ui_rem(8.0))
        .child(
            div()
                .text_size(ui_rem(10.5))
                .text_color(theme.text_muted.alpha(0.85))
                .whitespace_nowrap()
                .truncate()
                .child(i18n.msg_shared(AppSettingsKey::SettingsSearchKbdHint)),
        );
    if results.total_in_scope > results.displayed.len() {
        footer_inner = footer_inner.child(
            div()
                .flex_shrink_0()
                .text_size(ui_rem(10.5))
                .text_color(theme.text_muted)
                .whitespace_nowrap()
                .child(
                    i18n.fmt_shared(AppSettingsKey::settings_search_truncated_hint(
                        results.displayed.len(),
                        results.total_in_scope,
                    )),
                ),
        );
    }
    let pinned_footer = div()
        .w_full()
        .flex_shrink_0()
        .px(ui_rem(content_px))
        .py(ui_rem(7.0))
        .border_t_1()
        .border_color(theme.divider_hairline)
        .bg(theme.control_bg.alpha(0.5))
        .child(footer_inner);

    div()
        .relative()
        .flex_1()
        .min_w(ui_rem(0.0))
        .h_full()
        .flex()
        .flex_col()
        .overflow_hidden()
        .child(pinned_header)
        .child(vlist)
        .child(pinned_footer)
        .into_any_element()
}

/// Compact dismissible banner shown at the top of a target tab after jumping from search results.
pub fn render_search_context_banner(
    active_tab: &str,
    results: &SettingsSearchResults,
    active_highlight: Option<&SettingsHighlightTarget>,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreSettingsSearchCallback,
) -> AnyElement {
    let ct = &theme.components;
    let back_cb = Rc::clone(on_action);
    let clear_cb = Rc::clone(on_action);
    let anchors = results.anchors_for_tab(active_tab);

    let mut row = div()
        .w_full()
        .min_w(ui_rem(0.0))
        .mb(ui_rem(2.0))
        .px(ui_rem(ct.metrics.row_pad_x))
        .py(ui_rem(ct.metrics.row_pad_y))
        .rounded(ui_rem(ct.radius_md))
        .bg(theme.accent_subtle_bg)
        .border_1()
        .border_color(theme.accent.alpha(0.32))
        .flex()
        .flex_col()
        .gap(ui_rem(6.0))
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(ui_rem(8.0))
                .child(
                    Button::new(
                        "settings-search-back-btn",
                        format!(
                            "{} ({})",
                            i18n.msg(AppSettingsKey::SettingsSearchBackToResults),
                            results.total_all
                        ),
                        ct,
                    )
                    .variant(ButtonVariant::Subtle)
                    .size(ControlSize::Xs)
                    .icon(IconName::ChevronLeft)
                    .motion(*motion)
                    .on_click(move |window, cx| {
                        back_cb(CoreSettingsSearchAction::ShowResults, window, cx);
                    }),
                )
                .child(
                    IconButton::new("settings-search-banner-clear", IconName::Close, ct)
                        .variant(ButtonVariant::Ghost)
                        .size(ControlSize::Xs)
                        .tooltip(i18n.msg_shared(AppSettingsKey::SettingsSearchClear))
                        .motion(*motion)
                        .on_click(move |window, cx| {
                            clear_cb(CoreSettingsSearchAction::ClearSearch, window, cx);
                        }),
                ),
        );

    if anchors.len() >= 2 {
        let mut chips = div()
            .w_full()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(ui_rem(4.0));
        for (idx, (anchor_id, label)) in anchors.into_iter().take(6).enumerate() {
            let is_cur = active_highlight
                .is_some_and(|h| h.tab_id == active_tab && h.anchor_id == anchor_id);
            let cb = Rc::clone(on_action);
            let target = SettingsSearchJumpTarget {
                tab_id: active_tab.to_string(),
                anchor_id: Some(anchor_id),
                title: label.clone(),
                prefill_sub_query: None,
            };
            chips = chips.child(
                Chip::new(("settings-search-anchor-chip", idx), label, ct)
                    .active(is_cur)
                    .bordered(true)
                    .tone(Tone::Accent)
                    .size(ControlSize::Xs)
                    .motion(*motion)
                    .on_click(move |window, cx| {
                        cb(
                            CoreSettingsSearchAction::ActivateResult(target.clone()),
                            window,
                            cx,
                        );
                    }),
            );
        }
        row = row.child(chips);
    }

    row.into_any_element()
}

/// Wraps a Core settings section so jumping to `anchor_id` highlights it with a crisp
/// accent outline, left accent rail, a dismissible matched-setting badge, and a reliable
/// one-shot prepaint scroll into view.
#[allow(
    clippy::too_many_arguments,
    reason = "section highlight wrapper takes anchor, active highlight, scroll handle/bounds, pending flag, i18n, theme, motion, callback, and child"
)]
pub(crate) fn wrap_highlighted_section(
    anchor_id: &'static str,
    active_highlight: Option<&SettingsHighlightTarget>,
    content_scroll: Option<&ScrollHandle>,
    viewport_bounds: Option<&Rc<Cell<Option<Bounds<Pixels>>>>>,
    pending_scroll: Option<&Rc<Cell<bool>>>,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_search_action: Option<&CoreSettingsSearchCallback>,
    child: AnyElement,
) -> AnyElement {
    let Some(target) = active_highlight.filter(|h| h.anchor_id == anchor_id) else {
        return child;
    };

    let ct = &theme.components;
    let mut header_bar = div()
        .w_full()
        .mb(ui_rem(6.0))
        .pl(ui_rem(4.0))
        .flex()
        .items_center()
        .justify_between()
        .gap(ui_rem(8.0))
        .child(
            div()
                .min_w(ui_rem(0.0))
                .flex()
                .items_center()
                .gap(ui_rem(5.0))
                .px(ui_rem(7.0))
                .py(ui_rem(2.0))
                .rounded_full()
                .bg(theme.accent.alpha(if ct.is_light { 0.14 } else { 0.20 }))
                .child(Icon::new(IconName::Search, 11.0, theme.accent))
                .child(
                    div()
                        .min_w(ui_rem(0.0))
                        .text_size(ui_rem(10.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.accent)
                        .whitespace_nowrap()
                        .truncate()
                        .child(
                            i18n.fmt_shared(AppSettingsKey::settings_search_matched_section(
                                target.title.as_str(),
                            )),
                        ),
                ),
        );

    if let Some(cb) = on_search_action {
        let dismiss_cb = Rc::clone(cb);
        header_bar = header_bar.child(
            IconButton::new(
                SharedString::from(format!("settings-highlight-dismiss-{anchor_id}")),
                IconName::Close,
                ct,
            )
            .variant(ButtonVariant::Ghost)
            .box_size(20.0)
            .icon_size(ICON_SM - 2.0)
            .tooltip(i18n.msg_shared(AppSettingsKey::SettingsSearchDismissHighlight))
            .motion(*motion)
            .on_click(move |window, cx| {
                dismiss_cb(CoreSettingsSearchAction::ClearHighlight, window, cx);
            }),
        );
    }

    let mut box_el = div()
        .relative()
        .w_full()
        .min_w(ui_rem(0.0))
        .rounded(ui_rem(ct.radius_md + 2.0))
        .bg(theme.accent.alpha(if ct.is_light { 0.05 } else { 0.08 }))
        .border_1()
        .border_color(theme.accent.alpha(0.55))
        .p(ui_rem(9.0))
        .flex()
        .flex_col()
        .child(
            div()
                .absolute()
                .left(ui_rem(0.0))
                .top(ui_rem(8.0))
                .bottom(ui_rem(8.0))
                .w(ui_rem(3.0))
                .rounded_full()
                .bg(theme.accent),
        )
        .child(header_bar)
        .child(child);

    if let (Some(scroll), Some(vp_bounds_cell), Some(pending)) =
        (content_scroll, viewport_bounds, pending_scroll)
        && pending.get()
    {
        let scroll = scroll.clone();
        let vp_bounds_cell = Rc::clone(vp_bounds_cell);
        let pending_cell = Rc::clone(pending);
        box_el = box_el.child(
            canvas(
                move |bounds, window, _cx| {
                    if !pending_cell.get() {
                        return;
                    }
                    let Some(vp_bounds) = vp_bounds_cell.get() else {
                        // Viewport bounds probe runs on the same frame; schedule one repaint
                        // so we scroll as soon as the viewport rect has been measured.
                        window.refresh();
                        return;
                    };
                    pending_cell.set(false);
                    let cur_offset = scroll.offset();
                    let rel_y = f32::from(bounds.origin.y - vp_bounds.origin.y - cur_offset.y);
                    // Avoid clamping against stale `max_offset().y` from a previous shorter tab;
                    // GPUI's scroll container naturally clamps offset to its true content bounds.
                    let target_y = -(rel_y - 16.0).max(0.0);
                    scroll.set_offset(point(px(0.0), px(target_y)));
                    window.refresh();
                },
                |_, (), _, _| {},
            )
            .absolute()
            .inset_0(),
        );
    }

    box_el.into_any_element()
}
