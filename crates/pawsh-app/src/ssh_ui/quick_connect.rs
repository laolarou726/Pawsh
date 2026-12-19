//! Raycast / Linear-grade 560px frosted Quick Connect & Command Palette (`Cmd+K` / `Ctrl+Shift+K`).
//!
//! Uses `motion::animate_modal_enter` on the floating glass card, `17px` adaptive search
//! icons, `16px` Lucide SVG icons on every host & command row, quiet shortcut keycaps,
//! and minimal footer guidance.

use crate::chrome::{GlassTokens, resolve_color_tag};
use crate::icons::{ICON_SM, ICON_TOOLBAR, ICON_TOOLBAR_LG, IconName, render_icon};
use crate::motion::animate_modal_enter;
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

/// Renders the full-window scrim + smoothly animated centered 560px Command Palette.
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

    let (leading_icon, leading_color) = if query.starts_with('>') {
        (IconName::Command, theme.accent)
    } else if parse_quick_connect_target(query).is_some() {
        (IconName::Zap, theme.accent)
    } else {
        (IconName::Search, theme.text_muted)
    };

    let dismiss_action = on_action.clone();
    let focus_input = on_action.clone();
    let clear_input = on_action.clone();

    // Generous 48px omni-search header
    let mut input_row = div()
        .id("quick-connect-input-row")
        .h(px(48.0))
        .w_full()
        .px(px(16.0))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .border_b_1()
        .border_color(glass.divider)
        .cursor_text()
        .on_click(move |_ev, window, cx| {
            focus_input(
                SshUiAction::FocusInput(Some(SshInputFocus::QuickConnect)),
                window,
                cx,
            );
        })
        .child(render_icon(leading_icon, ICON_TOOLBAR_LG, leading_color));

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
                        .child("Connect (user@host:port), search hosts, or type > command…"),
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
        let hover_bg = glass.control_hover_bg;
        input_row = input_row.child(
            div()
                .id("quick-connect-clear")
                .w(px(22.0))
                .h(px(22.0))
                .rounded(px(5.0))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(move |s| s.bg(hover_bg))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_ev, window, cx| {
                    cx.stop_propagation();
                    clear_input(
                        SshUiAction::UpdateQuickConnectInput(String::new()),
                        window,
                        cx,
                    );
                })
                .child(render_icon(IconName::Close, ICON_SM, theme.text_muted)),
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
                .py(px(28.0))
                .flex()
                .justify_center()
                .text_xs()
                .text_color(theme.text_muted)
                .child("No matching hosts or commands. Type user@host[:port] to connect."),
        );
    } else {
        let mut last_section: Option<&'static str> = None;
        for (idx, item) in items.iter().enumerate() {
            let section = match item {
                QuickConnectItem::DirectTarget(_) => "Direct SSH",
                QuickConnectItem::Profile(_) => "SSH Hosts",
                QuickConnectItem::Command(_) => "Commands",
            };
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

    // Clean minimal footer hints strip
    let footer = div()
        .h(px(30.0))
        .w_full()
        .px(px(16.0))
        .border_t_1()
        .border_color(glass.divider)
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .text_size(px(11.0))
        .text_color(theme.text_muted)
        .child("↑↓ Navigate   ↵ Open   ⇧↵ Split   Esc Close")
        .child("> Commands");

    // Elevated frosted glass card (560px) with smooth slide-up + fade entrance
    let card = div()
        .id("quick-connect-card")
        .w(px(560.0))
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

    // Full-window backdrop scrim (click outside dismisses)
    div()
        .id("quick-connect-scrim")
        .absolute()
        .inset_0()
        .bg(glass.z5_scrim)
        .pt(px(84.0))
        .flex()
        .justify_center()
        .items_start()
        .on_mouse_down(MouseButton::Left, move |_ev, window, cx| {
            dismiss_action(SshUiAction::CancelModal, window, cx);
        })
        .child(animate_modal_enter("quick-connect-card-enter", card))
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
    let hover_bg = glass.control_hover_bg;
    let bg = if is_selected {
        glass.accent_tint
    } else {
        rgba(0x00000000).into()
    };

    match item {
        QuickConnectItem::DirectTarget(target) => {
            let act = on_action.clone();
            let t = target.clone();
            div()
                .id(row_id)
                .h(px(40.0))
                .mx(px(8.0))
                .px(px(10.0))
                .rounded(px(7.0))
                .cursor_pointer()
                .bg(bg)
                .hover(move |s| s.bg(hover_bg))
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .on_click(move |_ev, window, cx| {
                    act(SshUiAction::ConnectQuickTarget(t.clone()), window, cx);
                })
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(10.0))
                        .min_w(px(0.0))
                        .child(render_icon(IconName::Zap, ICON_TOOLBAR, theme.accent))
                        .child(
                            div()
                                .text_size(px(13.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.text)
                                .truncate()
                                .child(format!("Connect to {target}")),
                        ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .px(px(7.0))
                        .py(px(2.0))
                        .rounded(px(5.0))
                        .bg(glass.accent_tint)
                        .text_size(px(10.5))
                        .font_weight(FontWeight::MEDIUM)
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

            let icon_color =
                resolve_color_tag(profile.color_tag.as_deref(), theme).unwrap_or(theme.accent);
            let display_name = if profile.name.is_empty() {
                profile.display_address()
            } else {
                profile.name.clone()
            };
            let badge_label = if profile.source == SshProfileSource::ImportedSshConfig {
                Some("ssh_config".to_string())
            } else {
                profile.group.clone()
            };

            let split_hover_bg = glass.control_active_bg;

            let mut right = div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .flex_shrink_0();

            if let Some(badge) = badge_label {
                right = right.child(
                    div()
                        .px(px(6.0))
                        .py(px(2.0))
                        .rounded(px(4.0))
                        .bg(glass.pill_bg)
                        .text_size(px(10.0))
                        .text_color(theme.text_muted)
                        .child(badge),
                );
            }

            right = right.child(
                div()
                    .id(split_id)
                    .w(px(24.0))
                    .h(px(24.0))
                    .rounded(px(5.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(move |s| s.bg(split_hover_bg))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_ev, window, cx| {
                        cx.stop_propagation();
                        split_act(
                            SshUiAction::ConnectProfileInSplit(p_split.clone()),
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

            div()
                .id(row_id)
                .h(px(40.0))
                .mx(px(8.0))
                .px(px(10.0))
                .rounded(px(7.0))
                .cursor_pointer()
                .bg(bg)
                .hover(move |s| s.bg(hover_bg))
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .on_click(move |_ev, window, cx| {
                    act(SshUiAction::ConnectProfile(p_open.clone()), window, cx);
                })
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(10.0))
                        .min_w(px(0.0))
                        .child(render_icon(IconName::Server, ICON_TOOLBAR, icon_color))
                        .child(if profile.favorite {
                            render_icon(IconName::Star, ICON_SM, theme.warning).into_any_element()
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
                                .text_size(px(11.5))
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
                .h(px(38.0))
                .mx(px(8.0))
                .px(px(10.0))
                .rounded(px(7.0))
                .cursor_pointer()
                .bg(bg)
                .hover(move |s| s.bg(hover_bg))
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .on_click(move |_ev, window, cx| {
                    act(SshUiAction::ExecuteQuickCommand(c), window, cx);
                })
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(10.0))
                        .min_w(px(0.0))
                        .child(render_icon(
                            c.icon(),
                            ICON_TOOLBAR,
                            if is_selected {
                                theme.accent
                            } else {
                                theme.text_muted
                            },
                        ))
                        .child(
                            div()
                                .text_size(px(13.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.text)
                                .child(c.label()),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(theme.text_muted)
                                .truncate()
                                .child(c.description()),
                        ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .px(px(6.0))
                        .py(px(2.0))
                        .rounded(px(5.0))
                        .bg(glass.pill_bg)
                        .text_size(px(10.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text_muted)
                        .child(c.shortcut_hint()),
                )
                .into_any_element()
        }
    }
}
