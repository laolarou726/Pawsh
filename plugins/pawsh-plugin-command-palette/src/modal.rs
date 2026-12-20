//! Raycast / Linear-style 560px frosted Command Palette & Quick Connect modal and
//! Titlebar Search button renderer.
//!
//! Zero compile-time coupling to any transport plugin (`pawsh.ssh`, etc.): renders any
//! active [`pawsh_plugin_api::QuickConnectEntry`] alongside all active commands in
//! [`pawsh_plugin_api::CommandRegistry`].

use crate::search::{
    PaletteItem, PaletteSection, build_palette_items_i18n, has_direct_target,
    localized_command_category, localized_command_description, localized_command_title,
};
use crate::{CMD_TOGGLE_PALETTE, OVERLAY_ID, PLUGIN_ID, PaletteMsg};
use gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    ScrollHandle, StatefulInteractiveElement, Styled, div, px, rgba,
};
use pawsh_core::I18nSnapshot;
use pawsh_plugin_api::{CommandId, HostAction, QuickConnectEntry};
use pawsh_ui::{
    GlassTokens, HostActionSink, ICON_SM, ICON_TOOLBAR, ICON_TOOLBAR_LG, IconName, ResolvedTheme,
    WhenExt, WorkspaceRenderView, render_icon, render_icon_path, resolve_color_tag,
};
use std::cell::Cell;

/// Renders the quiet Search button in `TitlebarSlot::Right` toggling the Command Palette.
pub fn render_titlebar_search_button(
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let glass = GlassTokens::from_theme(view.theme);
    let is_open = view
        .active_overlay
        .is_some_and(|id| id.as_str() == OVERLAY_ID);

    let bg = if is_open {
        glass.control_active_bg
    } else {
        rgba(0x00000000).into()
    };
    let fg = if is_open {
        view.theme.accent
    } else {
        glass.tab_inactive_text
    };
    let hover_bg = glass.control_hover_bg;
    let toggle_sink = sink.clone();

    div()
        .id("titlebar-command-palette")
        .w(px(28.0))
        .h(px(26.0))
        .flex_shrink_0()
        .rounded(px(6.0))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .bg(bg)
        .hover(move |s| s.bg(hover_bg))
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .on_click(move |_ev, window, cx| {
            toggle_sink(
                HostAction::InvokeCommand(CommandId::from(CMD_TOGGLE_PALETTE)),
                window,
                cx,
            );
        })
        .child(render_icon(IconName::Search, ICON_TOOLBAR, fg))
        .into_any_element()
}

/// Renders the full-window scrim and motion-aware centered 560px Command Palette modal.
pub fn render_command_palette_modal(
    query: &str,
    selected: usize,
    input_focused: bool,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    render_command_palette_modal_with_scroll(query, selected, input_focused, None, view, sink)
}

/// Renders the full-window scrim and motion-aware responsive Command Palette modal with
/// keyboard selection scroll tracking.
pub fn render_command_palette_modal_with_scroll(
    query: &str,
    selected: usize,
    input_focused: bool,
    scroll: Option<(&ScrollHandle, &Cell<bool>)>,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme;
    let i18n = view.i18n.as_ref();
    let glass = GlassTokens::from_theme(theme);
    let trimmed = query.trim();
    let has_providers = !view.quick_connect.is_empty();
    let items = build_palette_items_i18n(trimmed, view.commands, view.quick_connect, Some(i18n));
    let selected_idx = if items.is_empty() {
        0
    } else {
        selected.min(items.len() - 1)
    };

    let vw = f32::from(view.viewport_size.width);
    let vh = f32::from(view.viewport_size.height);
    let card_w = if vw > 1.0 {
        (vw - 32.0).clamp(300.0, 560.0)
    } else {
        560.0
    };
    let top_pad = if vh > 1.0 {
        (vh * 0.12).clamp(24.0, 84.0)
    } else {
        84.0
    };
    let results_max_h = if vh > 1.0 {
        (vh - top_pad - 48.0 - 30.0 - 24.0).clamp(120.0, 340.0)
    } else {
        340.0
    };
    let title_max_w = (card_w * 0.46).clamp(116.0, 240.0);

    let (leading_icon, leading_color) = if trimmed.starts_with('>') {
        (IconName::Command, theme.accent)
    } else if has_direct_target(trimmed, view.quick_connect) {
        (IconName::Zap, theme.accent)
    } else {
        (IconName::Search, theme.text_muted)
    };

    let placeholder = if has_providers {
        i18n.t("palette.placeholder.with_providers").into_owned()
    } else {
        i18n.t("palette.placeholder.commands_only").into_owned()
    };

    let empty_hint = if has_providers {
        i18n.t("palette.empty.with_providers").into_owned()
    } else {
        i18n.t("palette.empty.commands_only").into_owned()
    };

    let dismiss_sink = sink.clone();
    let dismiss_right_sink = sink.clone();
    let focus_sink = sink.clone();
    let clear_sink = sink.clone();

    // Generous 48px omni-search input header
    let mut input_row = div()
        .id("command-palette-input-row")
        .h(px(48.0))
        .w_full()
        .flex_shrink_0()
        .px(px(16.0))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .border_b_1()
        .border_color(glass.divider)
        .cursor_text()
        .on_click(move |_ev, window, cx| {
            focus_sink(
                HostAction::plugin_message(PLUGIN_ID, PaletteMsg::FocusInput),
                window,
                cx,
            );
        })
        .child(render_icon(leading_icon, ICON_TOOLBAR_LG, leading_color));

    if query.is_empty() {
        input_row = input_row.child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .overflow_hidden()
                .flex()
                .flex_row()
                .items_center()
                .child(if input_focused {
                    div()
                        .w(px(1.5))
                        .h(px(16.0))
                        .mr(px(2.0))
                        .flex_shrink_0()
                        .bg(theme.accent)
                        .into_any_element()
                } else {
                    div().into_any_element()
                })
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .text_size(px(14.0))
                        .text_color(theme.text_muted)
                        .whitespace_nowrap()
                        .truncate()
                        .child(placeholder),
                ),
        );
    } else {
        input_row = input_row.child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .flex_row()
                .items_center()
                .overflow_hidden()
                .child(
                    div()
                        .min_w(px(0.0))
                        .text_size(px(14.0))
                        .text_color(theme.text)
                        .whitespace_nowrap()
                        .truncate()
                        .child(query.to_string()),
                )
                .child(if input_focused {
                    div()
                        .w(px(1.5))
                        .h(px(16.0))
                        .ml(px(1.0))
                        .flex_shrink_0()
                        .bg(theme.accent)
                        .into_any_element()
                } else {
                    div().into_any_element()
                }),
        );
    }

    if !query.is_empty() {
        let hover_bg = glass.control_hover_bg;
        input_row = input_row.child(
            div()
                .id("command-palette-clear")
                .w(px(22.0))
                .h(px(22.0))
                .flex_shrink_0()
                .rounded(px(5.0))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(move |s| s.bg(hover_bg))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_ev, window, cx| {
                    cx.stop_propagation();
                    clear_sink(
                        HostAction::plugin_message(PLUGIN_ID, PaletteMsg::ClearQuery),
                        window,
                        cx,
                    );
                })
                .child(render_icon(IconName::Close, ICON_SM, theme.text_muted)),
        );
    }

    // Scrollable results list grouped by section
    let mut results = div()
        .id("command-palette-results")
        .min_h(px(0.0))
        .max_h(px(results_max_h))
        .w_full()
        .overflow_y_scroll()
        .py(px(6.0))
        .flex()
        .flex_col()
        .gap(px(2.0));
    if let Some((handle, _)) = scroll {
        results = results.track_scroll(handle);
    }

    let mut selected_child_ix = None;
    if items.is_empty() {
        results = results.child(
            div()
                .px(px(16.0))
                .py(px(28.0))
                .flex()
                .justify_center()
                .text_xs()
                .text_color(theme.text_muted)
                .child(empty_hint),
        );
    } else {
        let mut last_section: Option<PaletteSection> = None;
        let mut child_ix = 0usize;
        for (idx, item) in items.iter().enumerate() {
            let section = item.section();
            if last_section != Some(section) {
                last_section = Some(section);
                results = results.child(
                    div()
                        .px(px(16.0))
                        .pt(if idx == 0 { px(4.0) } else { px(10.0) })
                        .pb(px(3.0))
                        .text_size(px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text_muted)
                        .whitespace_nowrap()
                        .truncate()
                        .child(i18n.t(section.i18n_key()).into_owned()),
                );
                child_ix += 1;
            }
            if idx == selected_idx {
                selected_child_ix = Some(child_ix);
            }
            results = results.child(render_palette_item(
                idx,
                item,
                idx == selected_idx,
                title_max_w,
                i18n,
                theme,
                &glass,
                sink,
            ));
            child_ix += 1;
        }
    }

    if let Some((handle, pending)) = scroll
        && pending.replace(false)
        && let Some(ci) = selected_child_ix
    {
        handle.scroll_to_item(ci);
    }

    let footer_left = if has_providers {
        i18n.t("palette.footer.with_providers").into_owned()
    } else {
        i18n.t("palette.footer.commands_only").into_owned()
    };

    let footer = div()
        .h(px(30.0))
        .w_full()
        .flex_shrink_0()
        .overflow_hidden()
        .px(px(16.0))
        .border_t_1()
        .border_color(glass.divider)
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .text_size(px(11.0))
        .text_color(theme.text_muted)
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .whitespace_nowrap()
                .truncate()
                .child(footer_left),
        )
        .child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .child(i18n.t("palette.footer.commands_prefix").into_owned()),
        );

    // Elevated frosted glass card (responsive up to 560px)
    let card = div()
        .id("command-palette-card")
        .w(px(card_w))
        .rounded(px(12.0))
        .overflow_hidden()
        .bg(glass.z5_modal)
        .border_1()
        .border_color(glass.subtle_border)
        .shadow(glass.z4_shadow())
        .relative()
        .flex()
        .flex_col()
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .on_mouse_down(MouseButton::Right, |_, _, cx| {
            cx.stop_propagation();
        })
        .child(
            div()
                .absolute()
                .top_0()
                .left(px(14.0))
                .right(px(14.0))
                .h(px(1.0))
                .bg(glass.specular_top),
        )
        .child(input_row)
        .child(results)
        .child(footer);

    // Full-window scrim (click outside dismisses)
    div()
        .id("command-palette-scrim")
        .absolute()
        .inset_0()
        .occlude()
        .bg(glass.z5_scrim)
        .pt(px(top_pad))
        .flex()
        .justify_center()
        .items_start()
        .on_scroll(|_, _, cx| {
            cx.stop_propagation();
        })
        .on_mouse_down(MouseButton::Left, move |_ev, window, cx| {
            dismiss_sink(
                HostAction::plugin_message(PLUGIN_ID, PaletteMsg::Close),
                window,
                cx,
            );
        })
        .on_mouse_down(MouseButton::Right, move |_ev, window, cx| {
            dismiss_right_sink(
                HostAction::plugin_message(PLUGIN_ID, PaletteMsg::Close),
                window,
                cx,
            );
        })
        .child(view.motion.wrap_modal_enter(
            "command-palette-card-enter",
            view.reduce_motion,
            card,
        ))
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_palette_item(
    idx: usize,
    item: &PaletteItem,
    is_selected: bool,
    title_max_w: f32,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    glass: &GlassTokens,
    sink: &HostActionSink,
) -> AnyElement {
    let hover_bg = glass.control_hover_bg;
    let bg = if is_selected {
        glass.accent_tint
    } else {
        rgba(0x00000000).into()
    };

    match item {
        PaletteItem::QuickConnect(entry) => {
            render_quick_connect_row(idx, entry, title_max_w, bg, hover_bg, theme, glass, sink)
        }
        PaletteItem::Command(spec) => {
            let act = sink.clone();
            let cmd_id = spec.id.clone();
            let icon_color = if is_selected {
                theme.accent
            } else {
                theme.text_muted
            };
            let leading = if let Some(path) = &spec.icon_path {
                render_icon_path(path.clone(), ICON_TOOLBAR, icon_color)
            } else {
                render_icon(IconName::Command, ICON_TOOLBAR, icon_color)
            };

            let title_text = localized_command_title(spec, Some(i18n)).into_owned();
            let desc_text = localized_command_description(spec, Some(i18n)).into_owned();
            let cat_text = localized_command_category(spec, Some(i18n)).into_owned();

            let mut row = div()
                .id(("cp-item", idx))
                .h(px(38.0))
                .mx(px(8.0))
                .px(px(10.0))
                .rounded(px(7.0))
                .overflow_hidden()
                .cursor_pointer()
                .bg(bg)
                .hover(move |s| s.bg(hover_bg))
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .on_click(move |_ev, window, cx| {
                    act(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            PaletteMsg::ExecuteCommand(cmd_id.clone()),
                        ),
                        window,
                        cx,
                    );
                })
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .overflow_hidden()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(10.0))
                        .child(leading)
                        .child(
                            div()
                                .flex_shrink_0()
                                .max_w(px(title_max_w))
                                .text_size(px(13.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.text)
                                .whitespace_nowrap()
                                .truncate()
                                .child(title_text),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .text_size(px(11.5))
                                .text_color(theme.text_muted)
                                .whitespace_nowrap()
                                .truncate()
                                .child(desc_text),
                        ),
                );

            let badge = spec
                .shortcut_hint()
                .map(str::to_string)
                .or_else(|| (!cat_text.is_empty()).then_some(cat_text));

            if let Some(hint) = badge {
                row = row.child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .px(px(6.0))
                        .py(px(2.0))
                        .rounded(px(5.0))
                        .bg(glass.pill_bg)
                        .text_size(px(10.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text_muted)
                        .child(hint),
                );
            }

            row.into_any_element()
        }
        PaletteItem::OpenLocalTab => {
            let open_sink = sink.clone();
            let split_sink = sink.clone();
            let split_hover_bg = glass.control_active_bg;
            let icon_color = if is_selected {
                theme.accent
            } else {
                theme.text_muted
            };

            div()
                .id(("cp-item", idx))
                .h(px(38.0))
                .mx(px(8.0))
                .px(px(10.0))
                .rounded(px(7.0))
                .overflow_hidden()
                .cursor_pointer()
                .bg(bg)
                .hover(move |s| s.bg(hover_bg))
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .on_click(move |_ev, window, cx| {
                    open_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            PaletteMsg::ExecuteLocalTab { split: false },
                        ),
                        window,
                        cx,
                    );
                })
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .overflow_hidden()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(10.0))
                        .child(render_icon(IconName::Terminal, ICON_TOOLBAR, icon_color))
                        .child(
                            div()
                                .flex_shrink_0()
                                .max_w(px(title_max_w))
                                .text_size(px(13.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.text)
                                .whitespace_nowrap()
                                .truncate()
                                .child(i18n.t("palette.local_tab.title").into_owned()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .text_size(px(11.5))
                                .text_color(theme.text_muted)
                                .whitespace_nowrap()
                                .truncate()
                                .child(i18n.t("palette.local_tab.desc").into_owned()),
                        ),
                )
                .child(
                    div()
                        .id(("cp-item-split", idx))
                        .w(px(24.0))
                        .h(px(24.0))
                        .flex_shrink_0()
                        .rounded(px(5.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(move |s| s.bg(split_hover_bg))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(move |_ev, window, cx| {
                            cx.stop_propagation();
                            split_sink(
                                HostAction::plugin_message(
                                    PLUGIN_ID,
                                    PaletteMsg::ExecuteLocalTab { split: true },
                                ),
                                window,
                                cx,
                            );
                        })
                        .child(render_icon(
                            IconName::SplitHorizontal,
                            ICON_SM,
                            theme.text_muted,
                        )),
                )
                .into_any_element()
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn render_quick_connect_row(
    idx: usize,
    entry: &QuickConnectEntry,
    title_max_w: f32,
    bg: gpui::Hsla,
    hover_bg: gpui::Hsla,
    theme: &ResolvedTheme,
    glass: &GlassTokens,
    sink: &HostActionSink,
) -> AnyElement {
    let open_sink = sink.clone();
    let split_sink = sink.clone();
    let open_target = entry.target.clone();
    let split_target = entry.target.clone();

    let icon_color = resolve_color_tag(entry.color_tag.as_deref(), theme).unwrap_or(theme.accent);
    let leading = if entry.is_direct {
        render_icon(IconName::Zap, ICON_TOOLBAR, theme.accent)
    } else if let Some(path) = &entry.icon_path {
        render_icon_path(path.clone(), ICON_TOOLBAR, icon_color)
    } else {
        render_icon(IconName::Server, ICON_TOOLBAR, icon_color)
    };

    let split_hover_bg = glass.control_active_bg;
    let mut right = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .flex_shrink_0();

    if let Some(badge) = &entry.badge {
        right = right.child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .px(px(6.0))
                .py(px(2.0))
                .rounded(px(4.0))
                .bg(if entry.is_direct {
                    glass.accent_tint
                } else {
                    glass.pill_bg
                })
                .text_size(px(10.0))
                .font_weight(if entry.is_direct {
                    FontWeight::MEDIUM
                } else {
                    FontWeight::NORMAL
                })
                .text_color(if entry.is_direct {
                    theme.accent
                } else {
                    theme.text_muted
                })
                .child(badge.clone()),
        );
    }

    right = right.child(
        div()
            .id(("cp-item-split", idx))
            .w(px(24.0))
            .h(px(24.0))
            .flex_shrink_0()
            .rounded(px(5.0))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(move |s| s.bg(split_hover_bg))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_ev, window, cx| {
                cx.stop_propagation();
                split_sink(
                    HostAction::plugin_message(
                        PLUGIN_ID,
                        PaletteMsg::ExecuteSplit(split_target.clone()),
                    ),
                    window,
                    cx,
                );
            })
            .child(render_icon(
                IconName::SplitHorizontal,
                ICON_SM,
                theme.text_muted,
            )),
    );

    let mut left = div()
        .flex_1()
        .min_w(px(0.0))
        .overflow_hidden()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .child(leading);

    if entry.favorite {
        left = left.child(render_icon(IconName::Star, ICON_SM, theme.warning));
    }

    let has_subtitle = !entry.subtitle.is_empty() && entry.subtitle != entry.title;
    left = left.child(
        div()
            .when(has_subtitle, |d| d.flex_shrink_0().max_w(px(title_max_w)))
            .when(!has_subtitle, |d| d.flex_1().min_w(px(0.0)))
            .text_size(px(13.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme.text)
            .whitespace_nowrap()
            .truncate()
            .child(entry.title.clone()),
    );

    if has_subtitle {
        left = left.child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .text_size(px(11.5))
                .text_color(theme.text_muted)
                .whitespace_nowrap()
                .truncate()
                .child(entry.subtitle.clone()),
        );
    }

    div()
        .id(("cp-item", idx))
        .h(px(40.0))
        .mx(px(8.0))
        .px(px(10.0))
        .rounded(px(7.0))
        .overflow_hidden()
        .cursor_pointer()
        .bg(bg)
        .hover(move |s| s.bg(hover_bg))
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(10.0))
        .on_click(move |_ev, window, cx| {
            open_sink(
                HostAction::plugin_message(
                    PLUGIN_ID,
                    PaletteMsg::ExecuteOpenTab(open_target.clone()),
                ),
                window,
                cx,
            );
        })
        .child(left)
        .child(right)
        .into_any_element()
}
