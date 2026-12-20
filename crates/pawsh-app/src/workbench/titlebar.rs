//! Minimal 38px Core frameless titlebar with plugin anchor slots (`TitlebarSlot::Left` /
//! `TitlebarSlot::Right`), zero-alloc tuple `ElementId` tab pills, and preserved
//! cross-platform window controls and brand emblem (`IconName::Pawsh`).

use gpui::{
    AnyElement, ElementId, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, WindowControlArea, div, px, rgba,
};
use pawsh_core::{ConnectionState, LOCAL_TRANSPORT_ID, SplitDirection};
use pawsh_plugin_api::{CommandId, HostAction, OverlayId, TitlebarSlot};
use pawsh_term::{LocalProfileCatalog, LocalProfileKind};
use pawsh_ui::icons::{ICON_INLINE, ICON_SM, ICON_TOOLBAR, IconName, render_icon, render_icon_path};
use pawsh_ui::theme_runtime::{
    GlassTokens, ResolvedTheme, resolve_color_tag, rgb_to_hsla, status_dot_color,
};
#[cfg(target_os = "macos")]
use pawsh_ui::window_chrome::MACOS_TRAFFIC_LIGHT_INSET;
#[cfg(not(target_os = "macos"))]
use pawsh_ui::window_chrome::NON_MACOS_LEFT_BRAND_INSET;
use pawsh_ui::window_chrome::{TITLEBAR_HEIGHT, handle_titlebar_drag_mouse_down};
use pawsh_ui::widgets::{overlay_shadow, quiet_icon_button, section_divider};
use pawsh_ui::{HostActionSink, TabSummary, UiExtensionRegistry, WorkspaceRenderView};

/// Popover ID for Core's local terminal profile switcher dropdown.
pub const CORE_POPOVER_LOCAL_PROFILES: &str = "pawsh.core.local_profiles";

/// Renders Core's minimal 38px titlebar.
///
/// When all plugins are disabled, ONLY platform insets, the Core tab strip, `+` New Local
/// Tab, drag spacer, Core `⚙` Preferences button, and native platform window controls appear.
pub fn render_core_titlebar(
    view: &WorkspaceRenderView<'_>,
    ui_extensions: &UiExtensionRegistry,
    local_profiles_open: bool,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let glass = GlassTokens::from_theme(theme);
    let env_style = view.active_env_style.map(pawsh_core::EnvironmentVisualStyle::clamped);
    let divider_color = env_style
        .as_ref()
        .and_then(|s| s.border_color)
        .map_or(glass.divider, |rgb| rgb_to_hsla(rgb, 0.45));

    let mut bar = div()
        .id("pawsh-titlebar")
        .h(px(TITLEBAR_HEIGHT))
        .w_full()
        .overflow_hidden()
        .flex()
        .flex_row()
        .items_center()
        .bg(glass.titlebar_bg)
        .border_b_1()
        .border_color(divider_color)
        .relative()
        .on_mouse_down(MouseButton::Left, |ev, window, _| {
            handle_titlebar_drag_mouse_down(ev, window);
        });

    // Optional Visual Environment Isolation top-bar color wash (non-interactive; preserves drag areas!).
    if let Some(env) = &env_style
        && let Some(tint_rgb) = env.titlebar_tint
        && env.titlebar_tint_alpha > 0.001
    {
        bar = bar.child(
            div()
                .absolute()
                .inset_0()
                .bg(rgb_to_hsla(tint_rgb, env.titlebar_tint_alpha)),
        );
    }

    // 1. Platform-specific left inset (macOS 78px traffic lights vs Win/Linux 36px Pawsh brand mark)
    bar = bar.child(render_left_platform_inset(theme));

    // 2. Left plugin slot (e.g. Sidebar toggle from `pawsh.ssh`) — omitted completely when empty!
    let left_items = ui_extensions.render_titlebar_slot(TitlebarSlot::Left, view, sink);
    if !left_items.is_empty() {
        let mut left_group = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(2.0))
            .flex_shrink_0()
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            });
        for item in left_items {
            left_group = left_group.child(item);
        }
        bar = bar.child(left_group).child(
            div()
                .h_full()
                .px(px(6.0))
                .flex()
                .items_center()
                .flex_shrink_0()
                .window_control_area(WindowControlArea::Drag)
                .child(div().w(px(1.0)).h(px(14.0)).bg(glass.divider)),
        );
    }

    // 3. Scrollable Core Tab Strip (shrinkable so right toolbar & window controls NEVER clip!)
    let mut tab_strip = div()
        .id("pawsh-tab-strip")
        .min_w(px(0.0))
        .flex_shrink(1.0)
        .flex()
        .flex_row()
        .items_center()
        .gap(px(3.0))
        .h_full()
        .py(px(5.0))
        .overflow_x_scroll();

    for tab in view.tabs {
        tab_strip = tab_strip.child(render_tab_pill(tab, view, &glass, ui_extensions, sink));
    }

    bar = bar.child(tab_strip);

    // 3b. Pinned `+ ▾` New Local Tab & Profile Switcher button immediately after the tab strip
    // so it stays reachable even when 10+ tabs overflow horizontally.
    let new_tab_sink = sink.clone();
    let profile_menu_sink = sink.clone();
    let plus_hover_bg = glass.control_hover_bg;
    let menu_active_bg = if local_profiles_open {
        glass.control_active_bg
    } else {
        rgba(0x00000000).into()
    };
    let menu_icon_fg = if local_profiles_open {
        theme.accent
    } else {
        glass.tab_inactive_text
    };
    bar = bar.child(
        div()
            .id("titlebar-new-tab-group")
            .ml(px(3.0))
            .h(px(26.0))
            .flex_shrink_0()
            .flex()
            .flex_row()
            .items_center()
            .rounded(px(6.0))
            .border_1()
            .border_color(glass.subtle_border)
            .bg(glass.control_bg)
            .overflow_hidden()
            .child(
                div()
                    .id("titlebar-new-tab")
                    .w(px(26.0))
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(move |s| s.bg(plus_hover_bg))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .on_click(move |_ev, window, cx| {
                        new_tab_sink(HostAction::OpenLocalTab, window, cx);
                    })
                    .child(render_icon(
                        IconName::Plus,
                        ICON_TOOLBAR,
                        glass.tab_inactive_text,
                    )),
            )
            .child(div().w(px(1.0)).h(px(14.0)).bg(glass.divider))
            .child(
                div()
                    .id("titlebar-profile-menu")
                    .w(px(20.0))
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .bg(menu_active_bg)
                    .hover(move |s| s.bg(plus_hover_bg))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .on_click(move |_ev, window, cx| {
                        profile_menu_sink(
                            HostAction::TogglePopover(OverlayId::new(CORE_POPOVER_LOCAL_PROFILES)),
                            window,
                            cx,
                        );
                    })
                    .child(render_icon(IconName::ChevronDown, 12.0, menu_icon_fg)),
            ),
    );

    // 4. Flexible Window Drag Spacer (adapts min-width on narrow viewports)
    let vp_w: f32 = view.viewport_size.width.into();
    let spacer_min_w = if vp_w < 840.0 { 16.0 } else { 32.0 };
    bar = bar.child(
        div()
            .id("titlebar-drag-spacer")
            .flex_1()
            .min_w(px(spacer_min_w))
            .h_full()
            .window_control_area(WindowControlArea::Drag),
    );

    // 5. Right utility toolbar: active plugin right controls + Core Preferences button
    let right_items = ui_extensions.render_titlebar_slot(TitlebarSlot::Right, view, sink);
    bar = bar.child(render_right_toolbar(right_items, view, &glass, sink));

    // 6. Platform-specific right window controls (Windows Fluent / Linux CSD)
    bar = bar.child(render_right_platform_controls(theme, &glass, sink));

    bar.into_any_element()
}

/// Renders the floating local terminal profiles dropdown anchored under the titlebar `+ ▾` button.
pub fn render_local_profiles_popover(
    catalog: &LocalProfileCatalog,
    effective_default_id: Option<&str>,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let i18n = view.i18n.as_ref();
    let hover_bg = theme.control_hover_bg;
    let action_hover_bg = theme.control_active_bg;

    let refresh_sink = sink.clone();
    let close_sink = sink.clone();
    let manage_sink = sink.clone();

    let vp_w: f32 = view.viewport_size.width.into();
    let vp_h: f32 = view.viewport_size.height.into();
    let popover_w = (vp_w - 24.0).clamp(240.0, 336.0);
    let list_max_h = (vp_h - TITLEBAR_HEIGHT - 140.0).clamp(120.0, 360.0);

    let header = div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(render_icon(IconName::Terminal, ICON_SM, theme.text_muted))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .text_size(px(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text_muted)
                        .whitespace_nowrap()
                        .truncate()
                        .child(i18n.t("core.profiles.popover_title").into_owned()),
                ),
        )
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(2.0))
                .child(quiet_icon_button(
                    "profiles-popover-refresh",
                    IconName::RefreshCw,
                    ICON_SM,
                    22.0,
                    false,
                    theme,
                    move |window, cx| {
                        refresh_sink(
                            HostAction::InvokeCommand(CommandId::new(
                                "core.refresh_local_profiles",
                            )),
                            window,
                            cx,
                        );
                    },
                ))
                .child(quiet_icon_button(
                    "profiles-popover-close",
                    IconName::Close,
                    ICON_SM,
                    22.0,
                    false,
                    theme,
                    move |window, cx| {
                        close_sink(HostAction::ClosePopover, window, cx);
                    },
                )),
        );

    let mut list = div()
        .id("local-profiles-popover-list")
        .w_full()
        .max_h(px(list_max_h))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap(px(2.0));

    if catalog.profiles.is_empty() {
        list = list.child(
            div()
                .px(px(8.0))
                .py(px(10.0))
                .text_size(px(12.0))
                .text_color(theme.text_muted)
                .child(i18n.t("core.profiles.empty").into_owned()),
        );
    } else {
        for (idx, profile) in catalog.profiles.iter().enumerate() {
            let is_default = effective_default_id.is_some_and(|d| d == profile.id);
            let target_open = profile.to_session_target();
            let target_split = target_open.clone();
            let open_sink = sink.clone();
            let split_sink = sink.clone();
            let grp = SharedString::from(format!("lp-row-grp-{idx}"));

            let icon_color = match profile.kind {
                LocalProfileKind::PowerShell => rgb_to_hsla(theme.palette.ansi.blue, 1.0),
                LocalProfileKind::Wsl => rgb_to_hsla(theme.palette.ansi.yellow, 1.0),
                LocalProfileKind::VisualStudio => rgb_to_hsla(theme.palette.ansi.magenta, 1.0),
                LocalProfileKind::Conda => rgb_to_hsla(theme.palette.ansi.green, 1.0),
                LocalProfileKind::GitBash => rgb_to_hsla(theme.palette.ansi.cyan, 1.0),
                LocalProfileKind::CommandPrompt
                | LocalProfileKind::UnixShell
                | LocalProfileKind::Custom => theme.text_muted,
            };

            let shortcut_hint = (idx < 9).then(|| {
                #[cfg(target_os = "macos")]
                {
                    format!("⌘⌥{}", idx + 1)
                }
                #[cfg(not(target_os = "macos"))]
                {
                    format!("Ctrl+Shift+{}", idx + 1)
                }
            });

            list = list.child(
                div()
                    .id(("local-profile-item", idx))
                    .group(grp.clone())
                    .w_full()
                    .px(px(8.0))
                    .py(px(6.0))
                    .rounded(px(6.0))
                    .bg(if is_default {
                        theme.accent_subtle_bg
                    } else {
                        rgba(0x00000000).into()
                    })
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .cursor_pointer()
                    .hover(move |s| {
                        if is_default {
                            s
                        } else {
                            s.bg(hover_bg)
                        }
                    })
                    .on_click(move |_, window, cx| {
                        open_sink(HostAction::OpenTab(target_open.clone()), window, cx);
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .flex_1()
                            .min_w(px(0.0))
                            .overflow_hidden()
                            .child(render_icon(IconName::Terminal, ICON_INLINE, icon_color))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .text_size(px(12.0))
                                    .font_weight(if is_default {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(theme.text)
                                    .whitespace_nowrap()
                                    .truncate()
                                    .child(profile.name.clone()),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .flex_shrink_0()
                            .child(if let Some(hint) = shortcut_hint {
                                div()
                                    .whitespace_nowrap()
                                    .text_size(px(10.5))
                                    .text_color(theme.text_muted)
                                    .child(hint)
                                    .into_any_element()
                            } else {
                                div().into_any_element()
                            })
                            .child(
                                div()
                                    .id(("local-profile-split", idx))
                                    .w(px(20.0))
                                    .h(px(20.0))
                                    .rounded(px(4.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .opacity(0.0)
                                    .group_hover(grp, |s| s.opacity(1.0))
                                    .hover(move |s| s.bg(action_hover_bg))
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation();
                                    })
                                    .on_click(move |_, window, cx| {
                                        cx.stop_propagation();
                                        split_sink(
                                            HostAction::SplitActive {
                                                direction: SplitDirection::Vertical,
                                                target: Some(target_split.clone()),
                                            },
                                            window,
                                            cx,
                                        );
                                    })
                                    .child(render_icon(
                                        IconName::SplitHorizontal,
                                        12.0,
                                        theme.text_muted,
                                    )),
                            ),
                    ),
            );
        }
    }

    let card = div()
        .id("local-profiles-popover")
        .w(px(popover_w))
        .p(px(10.0))
        .rounded(px(10.0))
        .bg(theme.popover_bg)
        .border_1()
        .border_color(theme.subtle_border)
        .shadow(overlay_shadow(theme))
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(header)
        .child(list)
        .child(section_divider(theme))
        .child(
            div()
                .id("local-profiles-open-settings")
                .w_full()
                .px(px(8.0))
                .py(px(6.0))
                .rounded(px(6.0))
                .flex()
                .items_center()
                .gap(px(6.0))
                .text_size(px(11.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.accent)
                .cursor_pointer()
                .hover(move |s| s.bg(hover_bg))
                .on_click(move |_, window, cx| {
                    manage_sink(HostAction::ClosePopover, window, cx);
                    manage_sink(
                        HostAction::OpenSettingsTab("terminal".to_string()),
                        window,
                        cx,
                    );
                })
                .child(render_icon(IconName::Settings, ICON_INLINE, theme.accent))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .whitespace_nowrap()
                        .truncate()
                        .child(i18n.t("core.profiles.manage").into_owned()),
                ),
        );

    let animated = view
        .motion
        .wrap_popover_enter("local-profiles-popover-anim", view.reduce_motion, card);

    let tab_count = f32::from(u16::try_from(view.tabs.len()).unwrap_or(u16::MAX));
    let max_left = (vp_w - popover_w - 12.0).max(12.0);
    let est_left = (120.0_f32 + tab_count * 140.0).min(max_left);

    div()
        .absolute()
        .top(px(TITLEBAR_HEIGHT + 4.0))
        .left(px(est_left))
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        .on_scroll(|_, _, cx| cx.stop_propagation())
        .child(animated)
        .into_any_element()
}

fn render_left_platform_inset(theme: &ResolvedTheme) -> AnyElement {
    #[cfg(target_os = "macos")]
    {
        let _ = theme;
        div()
            .id("titlebar-macos-spacer")
            .w(px(MACOS_TRAFFIC_LIGHT_INSET))
            .h_full()
            .flex_shrink_0()
            .window_control_area(WindowControlArea::Drag)
            .into_any_element()
    }

    #[cfg(not(target_os = "macos"))]
    {
        div()
            .id("titlebar-brand-spacer")
            .w(px(NON_MACOS_LEFT_BRAND_INSET))
            .h_full()
            .flex_shrink_0()
            .pl(px(10.0))
            .pr(px(8.0))
            .flex()
            .items_center()
            .justify_center()
            .window_control_area(WindowControlArea::Drag)
            .child(render_icon(IconName::Pawsh, ICON_TOOLBAR, theme.accent))
            .into_any_element()
    }
}

fn render_tab_pill(
    tab: &TabSummary,
    view: &WorkspaceRenderView<'_>,
    glass: &GlassTokens,
    ui_extensions: &UiExtensionRegistry,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let tab_id = tab.id;
    let tab_num = tab_id.as_u64();
    let is_remote = tab.transport_id != LOCAL_TRANSPORT_ID;

    let group_name = SharedString::from(format!("tab-grp-{tab_num}"));
    let dot_color = status_dot_color(&tab.connection_state, theme);
    let icon_color = if is_remote {
        resolve_color_tag(tab.color_tag.as_deref(), theme).unwrap_or(theme.accent)
    } else if tab.is_active {
        theme.text_muted
    } else {
        glass.tab_inactive_text
    };

    let bg = if tab.is_active {
        glass.tab_active_bg
    } else {
        rgba(0x00000000).into()
    };
    let border = if tab.is_active {
        glass.subtle_border
    } else {
        rgba(0x00000000).into()
    };
    let label_color = if !view.window_focused {
        glass.tab_inactive_text
    } else if tab.is_active {
        theme.text
    } else {
        glass.tab_inactive_text
    };

    let inactive_hover_bg = glass.control_hover_bg;
    let hover_text = theme.text;
    let close_hover_bg = glass.control_active_bg;

    let select_sink = sink.clone();
    let mid_close_sink = sink.clone();
    let close_sink = sink.clone();

    let mut pill = div()
        .id(ElementId::from(("tab-pill", tab_num)))
        .group(group_name.clone())
        .relative()
        .h(px(28.0))
        .min_w(px(116.0))
        .max_w(px(210.0))
        .px(px(9.0))
        .rounded(px(7.0))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .flex_shrink_0()
        .cursor_pointer()
        .bg(bg)
        .border_1()
        .border_color(border)
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .on_click(move |_ev, window, cx| {
            select_sink(HostAction::SelectTab(tab_id), window, cx);
        })
        .on_mouse_down(MouseButton::Middle, move |_ev, window, cx| {
            cx.stop_propagation();
            mid_close_sink(HostAction::CloseTab(tab_id), window, cx);
        });

    if tab.is_active {
        pill = pill.shadow(glass.tab_shadow());
    } else {
        pill = pill.hover(move |s| s.bg(inactive_hover_bg));
    }

    if tab.is_active {
        pill = pill.child(
            div()
                .absolute()
                .top_0()
                .left(px(8.0))
                .right(px(8.0))
                .h(px(1.0))
                .bg(glass.specular_top),
        );
    }

    // Leading protocol icon (plugin-provided path or Core terminal icon)
    let leading_icon = match &tab.icon_path {
        Some(path) => render_icon_path(path.clone(), ICON_INLINE, icon_color),
        None => render_icon(IconName::Terminal, ICON_INLINE, icon_color),
    };
    pill = pill.child(leading_icon);

    // Compact live status dot (shown for remote transports or non-connected local states)
    if is_remote || !matches!(tab.connection_state, ConnectionState::Connected) {
        pill = pill.child(
            div()
                .w(px(5.5))
                .h(px(5.5))
                .flex_shrink_0()
                .rounded_full()
                .bg(dot_color),
        );
    }

    // Tab title
    let mut title_el = div()
        .flex_1()
        .min_w(px(0.0))
        .text_size(px(12.0))
        .font_weight(if tab.is_active {
            FontWeight::MEDIUM
        } else {
            FontWeight::NORMAL
        })
        .text_color(label_color)
        .whitespace_nowrap()
        .truncate()
        .child(tab.title.clone());
    if !tab.is_active {
        title_el = title_el.group_hover(group_name.clone(), move |s| s.text_color(hover_text));
    }
    pill = pill.child(title_el);

    // Optional plugin tab badges (e.g. split pane count from `pawsh.split_panes`)
    for badge in ui_extensions.render_tab_badges(tab, view) {
        pill = pill.child(badge);
    }

    // Close tab micro-button
    let mut close_btn = div()
        .id(ElementId::from(("tab-close", tab_num)))
        .w(px(18.0))
        .h(px(18.0))
        .flex_shrink_0()
        .rounded(px(4.0))
        .flex()
        .items_center()
        .justify_center()
        .hover(move |s| s.bg(close_hover_bg))
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .on_click(move |_ev, window, cx| {
            cx.stop_propagation();
            close_sink(HostAction::CloseTab(tab_id), window, cx);
        })
        .child(render_icon(IconName::Close, ICON_SM, theme.text_muted));

    if !tab.is_active {
        close_btn = close_btn
            .opacity(0.0)
            .group_hover(group_name, |s| s.opacity(1.0));
    }

    pill = pill.child(close_btn);

    if tab.is_active {
        let env_tab_accent = view.active_env_style.and_then(|s| s.tab_accent);
        let accent_bar_color = if let Some(rgb) = env_tab_accent {
            rgb_to_hsla(rgb, if view.window_focused { 1.0 } else { 0.45 })
        } else if view.window_focused {
            theme.accent
        } else {
            rgb_to_hsla(theme.palette.colors.accent, 0.40)
        };
        pill = pill.child(
            div()
                .absolute()
                .bottom_0()
                .left(px(10.0))
                .right(px(10.0))
                .h(px(1.5))
                .rounded_full()
                .bg(accent_bar_color),
        );
    }

    view.motion.wrap_fade_in(
        ElementId::from(("tab-enter", tab_num)),
        view.motion.fast_duration,
        view.reduce_motion,
        pill,
    )
}

fn render_right_toolbar(
    plugin_items: Vec<AnyElement>,
    view: &WorkspaceRenderView<'_>,
    glass: &GlassTokens,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let hover_bg = glass.control_hover_bg;
    let icon_fg = glass.tab_inactive_text;

    let settings_bg = if view.settings_open {
        glass.control_active_bg
    } else {
        rgba(0x00000000).into()
    };
    let settings_fg = if view.settings_open {
        theme.accent
    } else {
        icon_fg
    };
    let settings_sink = sink.clone();

    #[cfg(target_os = "macos")]
    let trailing_pad = px(10.0);
    #[cfg(not(target_os = "macos"))]
    let trailing_pad = px(6.0);

    let mut row = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(2.0))
        .pr(trailing_pad)
        .flex_shrink_0();

    // Compact Visual Environment Isolation badge pill (Feature 15) when active session is tagged.
    let vp_w: f32 = view.viewport_size.width.into();
    let badge_max_w = if vp_w < 840.0 { 64.0 } else { 96.0 };
    if let Some(env) = view.active_env_style
        && !env.label.trim().is_empty()
    {
        let badge_rgb = env
            .border_color
            .or(env.titlebar_tint)
            .unwrap_or(theme.palette.colors.accent);
        row = row.child(
            div()
                .id("titlebar-env-badge")
                .h(px(20.0))
                .max_w(px(badge_max_w))
                .px(px(7.0))
                .mr(px(4.0))
                .rounded(px(5.0))
                .bg(rgb_to_hsla(badge_rgb, 0.22))
                .border_1()
                .border_color(rgb_to_hsla(badge_rgb, 0.65))
                .overflow_hidden()
                .flex()
                .items_center()
                .gap(px(4.0))
                .flex_shrink_0()
                .window_control_area(WindowControlArea::Drag)
                .child(
                    div()
                        .w(px(5.0))
                        .h(px(5.0))
                        .flex_shrink_0()
                        .rounded_full()
                        .bg(rgb_to_hsla(badge_rgb, 1.0)),
                )
                .child(
                    div()
                        .min_w(px(0.0))
                        .text_size(px(10.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text)
                        .whitespace_nowrap()
                        .truncate()
                        .child(env.label.clone()),
                ),
        );
    }

    if !plugin_items.is_empty() {
        let mut plugin_group = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(2.0))
            .flex_shrink_0()
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            });
        for item in plugin_items {
            plugin_group = plugin_group.child(item);
        }
        row = row.child(plugin_group);
    }

    // Core Preferences button — ALWAYS visible even in pure Core-only mode.
    row.child(
        div()
            .id("titlebar-settings")
            .w(px(28.0))
            .h(px(26.0))
            .flex_shrink_0()
            .rounded(px(6.0))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .bg(settings_bg)
            .hover(move |s| s.bg(hover_bg))
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .on_click(move |_ev, window, cx| {
                settings_sink(HostAction::ToggleSettings, window, cx);
            })
            .child(render_icon(IconName::Settings, ICON_TOOLBAR, settings_fg)),
    )
    .into_any_element()
}

fn render_right_platform_controls(
    theme: &ResolvedTheme,
    glass: &GlassTokens,
    sink: &HostActionSink,
) -> AnyElement {
    #[cfg(target_os = "macos")]
    {
        let _ = (theme, glass, sink);
        div().into_any_element()
    }

    #[cfg(target_os = "windows")]
    {
        let min_sink = sink.clone();
        let max_sink = sink.clone();
        let close_sink = sink.clone();
        let hover_bg = glass.control_hover_bg;
        let close_hover_bg: gpui::Hsla = rgba(0xE81123FF).into();
        let icon_fg = theme.text_muted;

        div()
            .flex()
            .flex_row()
            .items_center()
            .h_full()
            .flex_shrink_0()
            .child(
                div()
                    .h_full()
                    .px(px(4.0))
                    .flex()
                    .items_center()
                    .window_control_area(WindowControlArea::Drag)
                    .child(div().w(px(1.0)).h(px(14.0)).bg(glass.divider)),
            )
            .child(
                div()
                    .id("win-ctrl-min")
                    .w(px(46.0))
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .window_control_area(WindowControlArea::Min)
                    .hover(move |s| s.bg(hover_bg))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_ev, window, cx| {
                        min_sink(HostAction::WindowMinimize, window, cx);
                    })
                    .child(render_icon(IconName::Minimize, ICON_SM, icon_fg)),
            )
            .child(
                div()
                    .id("win-ctrl-max")
                    .w(px(46.0))
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .window_control_area(WindowControlArea::Max)
                    .hover(move |s| s.bg(hover_bg))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_ev, window, cx| {
                        max_sink(HostAction::WindowMaximize, window, cx);
                    })
                    .child(render_icon(IconName::Maximize, ICON_SM, icon_fg)),
            )
            .child(
                div()
                    .id("win-ctrl-close")
                    .group("win-ctrl-close-grp")
                    .w(px(46.0))
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .window_control_area(WindowControlArea::Close)
                    .hover(move |s| s.bg(close_hover_bg))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_ev, window, cx| {
                        close_sink(HostAction::WindowClose, window, cx);
                    })
                    .child(
                        render_icon(IconName::Close, ICON_SM, icon_fg).group_hover(
                            "win-ctrl-close-grp",
                            |s| s.text_color(gpui::white()),
                        ),
                    ),
            )
            .into_any_element()
    }

    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    {
        let min_sink = sink.clone();
        let max_sink = sink.clone();
        let close_sink = sink.clone();
        let hover_bg = glass.control_hover_bg;
        let close_hover_bg = rgb_to_hsla(theme.palette.colors.danger, 0.88);
        let icon_fg = theme.text_muted;

        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .pr(px(8.0))
            .h_full()
            .flex_shrink_0()
            .child(
                div()
                    .h_full()
                    .px(px(4.0))
                    .flex()
                    .items_center()
                    .window_control_area(WindowControlArea::Drag)
                    .child(div().w(px(1.0)).h(px(14.0)).bg(glass.divider)),
            )
            .child(
                div()
                    .id("linux-ctrl-min")
                    .w(px(28.0))
                    .h(px(28.0))
                    .rounded(px(6.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .window_control_area(WindowControlArea::Min)
                    .hover(move |s| s.bg(hover_bg))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_ev, window, cx| {
                        min_sink(HostAction::WindowMinimize, window, cx);
                    })
                    .child(render_icon(IconName::Minimize, ICON_SM, icon_fg)),
            )
            .child(
                div()
                    .id("linux-ctrl-max")
                    .w(px(28.0))
                    .h(px(28.0))
                    .rounded(px(6.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .window_control_area(WindowControlArea::Max)
                    .hover(move |s| s.bg(hover_bg))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_ev, window, cx| {
                        max_sink(HostAction::WindowMaximize, window, cx);
                    })
                    .child(render_icon(IconName::Maximize, ICON_SM, icon_fg)),
            )
            .child(
                div()
                    .id("linux-ctrl-close")
                    .group("linux-ctrl-close-grp")
                    .w(px(28.0))
                    .h(px(28.0))
                    .rounded(px(6.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .window_control_area(WindowControlArea::Close)
                    .hover(move |s| s.bg(close_hover_bg))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_ev, window, cx| {
                        close_sink(HostAction::WindowClose, window, cx);
                    })
                    .child(
                        render_icon(IconName::Close, ICON_SM, icon_fg).group_hover(
                            "linux-ctrl-close-grp",
                            |s| s.text_color(gpui::white()),
                        ),
                    ),
            )
            .into_any_element()
    }
}
