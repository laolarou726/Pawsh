//! Centered 560px frosted glass Quick Connect & Command Palette modal (`Cmd+K` / `Ctrl+Shift+K`).
//!
//! Accepts direct `user@host[:port]` input, fuzzy-filters saved and `~/.ssh/config` profiles,
//! and surfaces built-in workspace commands (`New Local Tab`, `Split Right`, `Split Down`,
//! `Toggle Acrylic Blur`, `Open Theme Settings`, etc.).

use crate::chrome::{GlassTokens, resolve_color_tag};
use crate::ssh_ui::{
    QuickConnectItem, SshInputFocus, SshUiAction, SshUiActionHandler, SshUiState,
    build_quick_connect_items, parse_quick_connect_target,
};
use crate::theme_runtime::ResolvedTheme;
use gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, div, px, rgba,
};
use pawsh_core::{SshProfile, SshProfileSource};

/// Renders the full-window backdrop scrim + centered 560px Quick Connect & Command Palette.
pub fn render_quick_connect_modal(
    ui_state: &SshUiState,
    saved_profiles: &[SshProfile],
    imported_profiles: &[SshProfile],
    theme: &ResolvedTheme,
    on_action: &SshUiActionHandler,
) -> impl IntoElement {
    let glass = GlassTokens::from_theme(theme);
    let query = ui_state.quick_connect_input.trim();
    let items = build_quick_connect_items(query, saved_profiles, imported_profiles);
    let selected_idx = if items.is_empty() {
        0
    } else {
        ui_state.quick_connect_selected.min(items.len() - 1)
    };

    let leading_icon = if query.starts_with('>') {
        ">"
    } else if parse_quick_connect_target(query).is_some() {
        "⚡"
    } else {
        "⌕"
    };

    let dismiss_action = on_action.clone();
    let focus_input = on_action.clone();
    let clear_input = on_action.clone();

    // Omni-search top input bar (46px)
    let mut input_row = div()
        .id("quick-connect-input-row")
        .h(px(46.0))
        .w_full()
        .px(px(14.0))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .border_b_1()
        .border_color(glass.hairline)
        .cursor_text()
        .on_click(move |_ev, window, cx| {
            focus_input(
                SshUiAction::FocusInput(Some(SshInputFocus::QuickConnect)),
                window,
                cx,
            );
        })
        .child(
            div()
                .flex_shrink_0()
                .text_sm()
                .font_weight(FontWeight::BOLD)
                .text_color(theme.accent)
                .child(leading_icon),
        );

    let input_focused = ui_state.focused_input == Some(SshInputFocus::QuickConnect);
    if ui_state.quick_connect_input.is_empty() {
        input_row = input_row.child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .flex_row()
                .items_center()
                .child(if input_focused {
                    div()
                        .w(px(1.5))
                        .h(px(16.0))
                        .mr(px(2.0))
                        .bg(theme.accent)
                        .into_any_element()
                } else {
                    div().into_any_element()
                })
                .child(
                    div()
                        .text_size(px(14.0))
                        .text_color(theme.text_muted)
                        .truncate()
                        .child("Connect (user@host:port), search SSH profiles, or type > command…"),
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
                        .text_size(px(14.0))
                        .text_color(theme.text)
                        .truncate()
                        .child(ui_state.quick_connect_input.clone()),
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

    if !ui_state.quick_connect_input.is_empty() {
        let hover_bg = glass.z3_hover;
        let hover_fg = theme.text;
        input_row = input_row.child(
            div()
                .id("quick-connect-clear")
                .w(px(20.0))
                .h(px(20.0))
                .rounded(px(4.0))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .text_xs()
                .text_color(theme.text_muted)
                .hover(move |s| s.bg(hover_bg).text_color(hover_fg))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_ev, window, cx| {
                    cx.stop_propagation();
                    clear_input(
                        SshUiAction::UpdateQuickConnectInput(String::new()),
                        window,
                        cx,
                    );
                })
                .child("×"),
        );
    }

    // Scrollable results list
    let mut results = div()
        .id("quick-connect-results")
        .max_h(px(340.0))
        .w_full()
        .overflow_y_scroll()
        .py(px(6.0))
        .flex()
        .flex_col()
        .gap(px(2.0));

    if items.is_empty() {
        results = results.child(
            div()
                .px(px(16.0))
                .py(px(24.0))
                .flex()
                .justify_center()
                .text_xs()
                .text_color(theme.text_muted)
                .child("No matching hosts or commands. Type user@host[:port] to connect directly."),
        );
    } else {
        let mut last_section: Option<&'static str> = None;
        for (idx, item) in items.iter().enumerate() {
            let section = match item {
                QuickConnectItem::DirectTarget(_) => "DIRECT SSH",
                QuickConnectItem::Profile(_) => "SSH PROFILES",
                QuickConnectItem::Command(_) => "COMMANDS",
            };
            if last_section != Some(section) {
                last_section = Some(section);
                results = results.child(
                    div()
                        .px(px(14.0))
                        .pt(if idx == 0 { px(2.0) } else { px(8.0) })
                        .pb(px(3.0))
                        .text_size(px(10.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text_muted)
                        .child(section),
                );
            }
            results = results.child(render_palette_item(
                idx,
                item,
                idx == selected_idx,
                theme,
                &glass,
                on_action,
            ));
        }
    }

    // Footer shortcut hints strip (28px)
    let footer = div()
        .h(px(28.0))
        .w_full()
        .px(px(14.0))
        .border_t_1()
        .border_color(glass.hairline)
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .text_size(px(10.0))
        .text_color(theme.text_muted)
        .child("↑↓ Navigate  ·  ↵ Open  ·  ⇧↵ Open in Split  ·  Esc Dismiss")
        .child("Type > for commands");

    // Floating Z4 card (560px)
    let card = div()
        .id("quick-connect-card")
        .w(px(560.0))
        .rounded(px(12.0))
        .overflow_hidden()
        .bg(glass.z4_overlay)
        .border_1()
        .border_color(glass.bright_rim)
        .shadow(glass.z4_shadow())
        .relative()
        .flex()
        .flex_col()
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            // Prevent clicks inside card from dismissing scrim
            cx.stop_propagation();
        })
        // Specular top edge highlight
        .child(
            div()
                .absolute()
                .top_0()
                .left(px(12.0))
                .right(px(12.0))
                .h(px(1.0))
                .bg(glass.specular_top),
        )
        .child(input_row)
        .child(results)
        .child(footer);

    // Full-window backdrop scrim (click outside dismisses)
    div()
        .id("quick-connect-scrim")
        .absolute()
        .inset_0()
        .bg(glass.z5_scrim)
        .pt(px(88.0))
        .flex()
        .justify_center()
        .items_start()
        .on_mouse_down(MouseButton::Left, move |_ev, window, cx| {
            dismiss_action(SshUiAction::CancelModal, window, cx);
        })
        .child(card)
}

fn render_palette_item(
    idx: usize,
    item: &QuickConnectItem,
    is_selected: bool,
    theme: &ResolvedTheme,
    glass: &GlassTokens,
    on_action: &SshUiActionHandler,
) -> AnyElement {
    let row_id = SharedString::from(format!("qc-item-{idx}"));
    let hover_bg = glass.z3_hover;
    let bg = if is_selected {
        glass.accent_tint
    } else {
        rgba(0x00000000).into()
    };
    let border = if is_selected {
        glass.accent_border
    } else {
        rgba(0x00000000).into()
    };

    match item {
        QuickConnectItem::DirectTarget(target) => {
            let act = on_action.clone();
            let t = target.clone();
            div()
                .id(row_id)
                .h(px(38.0))
                .mx(px(6.0))
                .px(px(10.0))
                .rounded(px(6.0))
                .cursor_pointer()
                .bg(bg)
                .border_1()
                .border_color(border)
                .hover(move |s| s.bg(hover_bg))
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .on_click(move |_ev, window, cx| {
                    act(SshUiAction::ConnectQuickTarget(t.clone()), window, cx);
                })
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .min_w(px(0.0))
                        .child(div().text_xs().text_color(theme.accent).child("⚡"))
                        .child(
                            div()
                                .text_size(px(13.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.text)
                                .truncate()
                                .child(format!("Connect via SSH → {target}")),
                        ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .px(px(6.0))
                        .py(px(2.0))
                        .rounded(px(4.0))
                        .bg(glass.accent_tint)
                        .border_1()
                        .border_color(glass.accent_border)
                        .text_size(px(10.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.accent)
                        .child("Quick SSH"),
                )
                .into_any_element()
        }

        QuickConnectItem::Profile(profile) => {
            let act = on_action.clone();
            let split_act = on_action.clone();
            let p_open = (**profile).clone();
            let p_split = (**profile).clone();
            let split_id = SharedString::from(format!("qc-item-split-{idx}"));

            let dot_color = resolve_color_tag(profile.color_tag.as_deref(), theme)
                .unwrap_or(theme.accent);
            let display_name = if profile.name.is_empty() {
                profile.display_address()
            } else {
                profile.name.clone()
            };
            let badge_label = if profile.source == SshProfileSource::ImportedSshConfig {
                Some("~/.ssh/config".to_string())
            } else {
                profile.group.clone()
            };

            let split_hover_bg = glass.z3_elevated;
            let split_hover_fg = theme.text;

            let mut right = div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .flex_shrink_0();

            if let Some(badge) = badge_label {
                right = right.child(
                    div()
                        .px(px(5.0))
                        .py(px(1.0))
                        .rounded(px(4.0))
                        .bg(glass.z3_elevated)
                        .border_1()
                        .border_color(glass.hairline)
                        .text_size(px(10.0))
                        .text_color(theme.text_muted)
                        .child(badge),
                );
            }

            right = right.child(
                div()
                    .id(split_id)
                    .px(px(5.0))
                    .py(px(2.0))
                    .rounded(px(4.0))
                    .cursor_pointer()
                    .text_size(px(10.0))
                    .text_color(theme.text_muted)
                    .hover(move |s| s.bg(split_hover_bg).text_color(split_hover_fg))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_ev, window, cx| {
                        cx.stop_propagation();
                        split_act(
                            SshUiAction::ConnectProfileInSplit(p_split.clone()),
                            window,
                            cx,
                        );
                    })
                    .child("◫ Split"),
            );

            div()
                .id(row_id)
                .h(px(38.0))
                .mx(px(6.0))
                .px(px(10.0))
                .rounded(px(6.0))
                .cursor_pointer()
                .bg(bg)
                .border_1()
                .border_color(border)
                .hover(move |s| s.bg(hover_bg))
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .on_click(move |_ev, window, cx| {
                    act(SshUiAction::ConnectProfile(p_open.clone()), window, cx);
                })
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .min_w(px(0.0))
                        .child(
                            div()
                                .w(px(7.0))
                                .h(px(7.0))
                                .flex_shrink_0()
                                .rounded_full()
                                .bg(dot_color),
                        )
                        .child(if profile.favorite {
                            div()
                                .flex_shrink_0()
                                .text_size(px(11.0))
                                .text_color(theme.warning)
                                .child("★")
                                .into_any_element()
                        } else {
                            div().into_any_element()
                        })
                        .child(
                            div()
                                .text_size(px(13.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.text)
                                .truncate()
                                .child(display_name),
                        )
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(theme.text_muted)
                                .truncate()
                                .child(profile.display_address()),
                        ),
                )
                .child(right)
                .into_any_element()
        }

        QuickConnectItem::Command(cmd) => {
            let act = on_action.clone();
            let c = *cmd;
            div()
                .id(row_id)
                .h(px(36.0))
                .mx(px(6.0))
                .px(px(10.0))
                .rounded(px(6.0))
                .cursor_pointer()
                .bg(bg)
                .border_1()
                .border_color(border)
                .hover(move |s| s.bg(hover_bg))
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .on_click(move |_ev, window, cx| {
                    act(SshUiAction::ExecuteQuickCommand(c), window, cx);
                })
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .min_w(px(0.0))
                        .child(
                            div()
                                .w(px(18.0))
                                .flex_shrink_0()
                                .flex()
                                .justify_center()
                                .text_size(px(11.0))
                                .text_color(theme.accent)
                                .child(c.glyph()),
                        )
                        .child(
                            div()
                                .text_size(px(12.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.text)
                                .child(c.label()),
                        )
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(theme.text_muted)
                                .truncate()
                                .child(c.description()),
                        ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .px(px(5.0))
                        .py(px(1.0))
                        .rounded(px(4.0))
                        .bg(glass.z3_elevated)
                        .border_1()
                        .border_color(glass.hairline)
                        .text_size(px(10.0))
                        .text_color(theme.text_muted)
                        .child(c.shortcut_hint()),
                )
                .into_any_element()
        }
    }
}
