//! Minimal 38px Core frameless titlebar with plugin anchor slots (`TitlebarSlot::Left` /
//! `TitlebarSlot::Right`), zero-alloc tuple `ElementId` tab pills, and preserved
//! cross-platform window controls and brand emblem (`IconName::Pawsh`).

use gpui::{
    AnyElement, ElementId, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    StatefulInteractiveElement, Styled, Window, WindowControlArea, div, px, rgba,
};
use pawsh_components::{
    ButtonVariant, Divider, Icon, IconButton, IconSource, Popover, TabPill, Tone, TooltipView,
};
use pawsh_core::{ConnectionState, LOCAL_TRANSPORT_ID, SplitDirection, TabId};
use pawsh_motion::{
    MotionChannel, MotionTokens, PopoverEdge, PresencePhase, SmoothScrollExt, SpringPreset,
    lerp_hsla, with_hover_motion, with_motion_value,
};
use pawsh_plugin_api::{
    CommandId, HostAction, OverlayId, TerminalProgressState, TerminalProgressUpdate, TitlebarSlot,
};
use pawsh_term::{LocalProfileCatalog, LocalProfileKind};
use pawsh_ui::icons::{ICON_INLINE, ICON_SM, ICON_TOOLBAR, IconName, render_icon};
use pawsh_ui::theme_runtime::{
    GlassTokens, ResolvedTheme, resolve_color_tag, rgb_to_hsla, status_dot_color,
};
#[cfg(target_os = "macos")]
use pawsh_ui::window_chrome::MACOS_TRAFFIC_LIGHT_INSET;
#[cfg(not(target_os = "macos"))]
use pawsh_ui::window_chrome::NON_MACOS_LEFT_BRAND_INSET;
use pawsh_ui::window_chrome::{TITLEBAR_HEIGHT, handle_titlebar_drag_mouse_down};
use pawsh_ui::{
    AcrylicBackdrop, AcrylicSurfaceKind, HostActionSink, TabSummary, UiExtensionRegistry,
    WorkspaceRenderView,
};
use std::collections::HashMap;

/// Popover ID for Core's local terminal profile switcher dropdown.
pub const CORE_POPOVER_LOCAL_PROFILES: &str = "pawsh.core.local_profiles";

/// Optional compact update status pill rendered in the titlebar right toolbar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TitlebarUpdateBadge {
    pub label: String,
    pub ready_to_install: bool,
    pub downloading: bool,
}

/// Renders Core's minimal 38px titlebar.
///
/// When all plugins are disabled, ONLY platform insets, the Core tab strip, `+` New Local
/// Tab, drag spacer, Core `⚙` Preferences button, and native platform window controls appear.
#[allow(clippy::too_many_arguments)]
pub fn render_core_titlebar<S: std::hash::BuildHasher>(
    view: &WorkspaceRenderView<'_>,
    ui_extensions: &mut UiExtensionRegistry,
    window: &Window,
    local_profiles_open: bool,
    window_maximized: bool,
    always_on_top: bool,
    tab_progress: &HashMap<TabId, TerminalProgressUpdate, S>,
    update_badge: Option<&TitlebarUpdateBadge>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let glass = GlassTokens::from_theme(theme);
    let env_style = view
        .active_env_style
        .map(pawsh_core::EnvironmentVisualStyle::clamped);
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
        })
        .child(AcrylicBackdrop::new(
            AcrylicSurfaceKind::DockedPanel,
            glass.titlebar_bg,
            &theme.components,
        ));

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

    // 3. Scrollable Tab Strip — delegates to active tab-strip plugin (e.g. `pawsh.tabs`) when
    // enabled, otherwise falls back to Core's minimal scrollable `TabPill` row.
    if let Some(plugin_strip) = ui_extensions.render_tab_strip(view, window, sink) {
        bar = bar.child(plugin_strip);
    } else {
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
            let progress = tab_progress.get(&tab.id).copied();
            tab_strip = tab_strip.child(render_tab_pill(
                tab,
                progress,
                view,
                &glass,
                ui_extensions,
                sink,
            ));
        }

        bar = bar.child(tab_strip.smooth_scroll());
    }

    // 3b. Pinned `+ ▾` New Local Tab & Profile Switcher button immediately after the tab strip
    // so it stays reachable even when 10+ tabs overflow horizontally.
    let new_tab_sink = sink.clone();
    let profile_menu_sink = sink.clone();
    let plus_hover_bg = glass.control_hover_bg;
    let plus_active_bg = glass.control_active_bg;
    let icon_hover_fg = theme.text;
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
    let chevron_target = if local_profiles_open { 180.0 } else { 0.0 };
    let chevron_el = with_motion_value(
        "titlebar-profile-chevron",
        div().flex().items_center().justify_center(),
        chevron_target,
        view.motion,
        SpringPreset::Snappy,
        MotionTokens::DEFAULT.fast,
        move |wrap, deg| {
            wrap.child(Icon::new(IconName::ChevronDown, 12.0, menu_icon_fg).rotate_deg(deg))
        },
    )
    .channel(MotionChannel::Control);
    let tab_inactive_text = glass.tab_inactive_text;
    let comp_copy = theme.components;
    let motion_copy = *view.motion;
    let new_tab_tip = view.i18n.t("core.tooltip.new_local_tab").into_owned();
    let profile_menu_tip = view.i18n.t("core.tooltip.terminal_profiles").into_owned();
    bar = bar.child(
        div()
            .id("titlebar-new-tab-group")
            .ml(px(3.0))
            .h(px(26.0))
            .flex_shrink_0()
            .flex()
            .flex_row()
            .items_stretch()
            .rounded(px(6.0))
            .border_1()
            .border_color(glass.subtle_border)
            .bg(glass.control_bg)
            .overflow_hidden()
            .child(with_hover_motion(
                "titlebar-new-tab-hover",
                true,
                view.motion,
                move |hover_t| {
                    let bg = lerp_hsla(rgba(0x00000000).into(), plus_hover_bg, hover_t);
                    let icon_fg = lerp_hsla(tab_inactive_text, icon_hover_fg, hover_t);
                    div()
                        .id("titlebar-new-tab")
                        .w(px(26.0))
                        .h_full()
                        .bg(bg)
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .tooltip(TooltipView::for_shortcut(
                            new_tab_tip,
                            if cfg!(target_os = "macos") {
                                "⌘T"
                            } else {
                                "Ctrl+Shift+T"
                            },
                            &comp_copy,
                            motion_copy,
                        ))
                        .active(move |s| s.bg(plus_active_bg))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        .on_click(move |_ev, window, cx| {
                            new_tab_sink(HostAction::OpenLocalTab, window, cx);
                        })
                        .child(render_icon(IconName::Plus, ICON_TOOLBAR, icon_fg))
                },
            ))
            .child(
                div()
                    .h_full()
                    .flex()
                    .items_center()
                    .child(div().w(px(1.0)).h(px(14.0)).bg(glass.divider)),
            )
            .child(with_hover_motion(
                "titlebar-profile-menu-hover",
                true,
                view.motion,
                move |hover_t| {
                    let bg = lerp_hsla(menu_active_bg, plus_hover_bg, hover_t);
                    div()
                        .id("titlebar-profile-menu")
                        .w(px(20.0))
                        .h_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .tooltip(TooltipView::for_text(
                            profile_menu_tip,
                            &comp_copy,
                            motion_copy,
                        ))
                        .bg(bg)
                        .active(move |s| s.bg(plus_active_bg))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        .on_click(move |_ev, window, cx| {
                            profile_menu_sink(
                                HostAction::TogglePopover(OverlayId::new(
                                    CORE_POPOVER_LOCAL_PROFILES,
                                )),
                                window,
                                cx,
                            );
                        })
                        .child(chevron_el)
                },
            )),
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

    // 5. Right utility toolbar: active plugin right controls + optional update pill + Always on Top + Core Preferences
    let right_items = ui_extensions.render_titlebar_slot(TitlebarSlot::Right, view, sink);
    bar = bar.child(render_right_toolbar(
        right_items,
        always_on_top,
        update_badge,
        view,
        &glass,
        sink,
    ));

    // 6. Platform-specific right window controls (Windows Fluent / Linux CSD)
    bar = bar.child(render_right_platform_controls(
        theme,
        &glass,
        view,
        window_maximized,
        sink,
    ));

    bar.into_any_element()
}

/// Renders the floating local terminal profiles dropdown anchored under the titlebar `+ ▾` button.
///
/// Slides smoothly **downward** from the titlebar (`PopoverEdge::Top`) on enter and glides back up
/// click-through on exit via [`PresencePhase`].
pub fn render_local_profiles_popover(
    catalog: &LocalProfileCatalog,
    effective_default_id: Option<&str>,
    presence: (PresencePhase, f32),
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let (phase, progress) = presence;
    if !phase.is_mounted() {
        return div().into_any_element();
    }

    let theme = view.theme.as_ref();
    let comp = &theme.components;
    let motion = *view.motion;
    let i18n = view.i18n.as_ref();
    let exiting = phase.is_exiting();
    let hover_bg = theme.control_hover_bg;
    let default_hover_bg = comp.accent_subtle_hover();
    let action_hover_bg = theme.control_active_bg;
    let split_hover_fg = theme.text;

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
                .child(
                    IconButton::new("profiles-popover-refresh", IconName::RefreshCw, comp)
                        .variant(ButtonVariant::Ghost)
                        .box_size(22.0)
                        .icon_size(ICON_SM)
                        .disabled(exiting)
                        .tooltip(i18n.t("core.tooltip.refresh_profiles").into_owned())
                        .motion(motion)
                        .on_click(move |window, cx| {
                            refresh_sink(
                                HostAction::InvokeCommand(CommandId::new(
                                    "core.refresh_local_profiles",
                                )),
                                window,
                                cx,
                            );
                        }),
                )
                .child(
                    IconButton::new("profiles-popover-close", IconName::Close, comp)
                        .variant(ButtonVariant::Ghost)
                        .box_size(22.0)
                        .icon_size(ICON_SM)
                        .disabled(exiting)
                        .tooltip(i18n.t("core.tooltip.close").into_owned())
                        .motion(motion)
                        .on_click(move |window, cx| {
                            close_sink(HostAction::ClosePopover, window, cx);
                        }),
                ),
        );

    let mut list = div()
        .id("local-profiles-popover-list")
        .w_full()
        .max_h(px(list_max_h))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap(px(2.0))
        .smooth_scroll();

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

            let icon_color = match profile.kind {
                LocalProfileKind::PowerShell => rgb_to_hsla(theme.palette.ansi.blue, 1.0),
                LocalProfileKind::Wsl => comp.warning,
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

            let base_bg = if is_default {
                theme.accent_subtle_bg
            } else {
                rgba(0x00000000).into()
            };
            let target_hover_bg = if is_default {
                default_hover_bg
            } else {
                hover_bg
            };
            let profile_name = profile.name.clone();
            let split_tip = i18n.t("core.tooltip.open_in_split").into_owned();
            let comp_copy = *comp;
            let text_muted = theme.text_muted;
            let text_fg = theme.text;

            let row_el = with_hover_motion(
                ("local-profile-item-hover", idx),
                !exiting,
                &motion,
                move |row_hover_t| {
                    let cur_bg = lerp_hsla(base_bg, target_hover_bg, row_hover_t);
                    let mut item_el = div()
                        .id(("local-profile-item", idx))
                        .w_full()
                        .px(px(8.0))
                        .py(px(6.0))
                        .rounded(px(6.0))
                        .bg(cur_bg)
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0));

                    if !exiting {
                        item_el = item_el.cursor_pointer().on_click(move |_, window, cx| {
                            open_sink(HostAction::OpenTab(target_open.clone()), window, cx);
                        });
                    }

                    let split_btn = with_hover_motion(
                        ("local-profile-split-hover", idx),
                        !exiting,
                        &motion,
                        move |btn_hover_t| {
                            let sbg =
                                lerp_hsla(rgba(0x00000000).into(), action_hover_bg, btn_hover_t);
                            let sfg = lerp_hsla(text_muted, split_hover_fg, btn_hover_t);
                            let mut btn = div()
                                .id(("local-profile-split", idx))
                                .w(px(20.0))
                                .h(px(20.0))
                                .rounded(px(4.0))
                                .bg(sbg)
                                .flex()
                                .items_center()
                                .justify_center()
                                .tooltip(TooltipView::for_text(split_tip, &comp_copy, motion))
                                .opacity(row_hover_t)
                                .child(render_icon(IconName::SplitHorizontal, 12.0, sfg));

                            if !exiting {
                                btn = btn
                                    .cursor_pointer()
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation();
                                    })
                                    .on_click(move |_, window, cx| {
                                        cx.stop_propagation();
                                        split_sink(
                                            HostAction::SplitActive {
                                                direction: SplitDirection::Horizontal,
                                                target: Some(target_split.clone()),
                                            },
                                            window,
                                            cx,
                                        );
                                    });
                            }
                            btn
                        },
                    );

                    item_el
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
                                        .text_color(text_fg)
                                        .whitespace_nowrap()
                                        .truncate()
                                        .child(profile_name),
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
                                        .text_color(text_muted)
                                        .child(hint)
                                        .into_any_element()
                                } else {
                                    div().into_any_element()
                                })
                                .child(split_btn),
                        )
                },
            );

            list = list.child(row_el);
        }
    }

    let manage_label = i18n.t("core.profiles.manage").into_owned();
    let manage_accent = theme.accent;
    let manage_row = with_hover_motion(
        "local-profiles-open-settings-hover",
        !exiting,
        &motion,
        move |hover_t| {
            let bg = lerp_hsla(rgba(0x00000000).into(), hover_bg, hover_t);
            let mut row = div()
                .id("local-profiles-open-settings")
                .w_full()
                .px(px(8.0))
                .py(px(6.0))
                .rounded(px(6.0))
                .bg(bg)
                .flex()
                .items_center()
                .gap(px(6.0))
                .text_size(px(11.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(manage_accent)
                .child(render_icon(IconName::Settings, ICON_INLINE, manage_accent))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .whitespace_nowrap()
                        .truncate()
                        .child(manage_label),
                );
            if !exiting {
                row = row.cursor_pointer().on_click(move |_, window, cx| {
                    manage_sink(HostAction::ClosePopover, window, cx);
                    manage_sink(
                        HostAction::OpenSettingsTab("terminal".to_string()),
                        window,
                        cx,
                    );
                });
            }
            row
        },
    );

    let popover = Popover::new("local-profiles-popover", comp)
        .edge(PopoverEdge::Top)
        .width(popover_w)
        .padding(10.0)
        .presence(phase, progress)
        .motion(motion)
        .child(header)
        .child(list)
        .child(Divider::horizontal(comp))
        .child(manage_row);

    let tab_count = f32::from(u16::try_from(view.tabs.len()).unwrap_or(u16::MAX));
    let base_left = if cfg!(target_os = "macos") {
        96.0_f32
    } else {
        56.0_f32
    };
    let max_left = (vp_w - popover_w - 12.0).max(12.0);
    let est_left = (base_left + tab_count * 144.0).clamp(12.0, max_left);

    let mut anchor = div()
        .absolute()
        .top(px(TITLEBAR_HEIGHT + 4.0))
        .left(px(est_left))
        .child(popover);

    if !exiting {
        anchor = anchor
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation());
    }

    anchor.into_any_element()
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
    progress: Option<TerminalProgressUpdate>,
    view: &WorkspaceRenderView<'_>,
    glass: &GlassTokens,
    ui_extensions: &UiExtensionRegistry,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let tab_id = tab.id;
    let tab_num = tab_id.as_u64();
    let is_remote = tab.transport_id != LOCAL_TRANSPORT_ID;

    let mut comp_theme = theme.components;
    comp_theme.elevated = glass.tab_active_bg;
    comp_theme.border_subtle = glass.subtle_border;
    comp_theme.specular_rim = glass.specular_top;
    comp_theme.control_hover = glass.control_hover_bg;
    comp_theme.text_muted = glass.tab_inactive_text;
    if !view.window_focused {
        comp_theme.text = glass.tab_inactive_text;
    }

    let env_tab_accent = if tab.is_active {
        view.active_env_style.and_then(|s| s.tab_accent)
    } else {
        None
    };
    if let Some(rgb) = env_tab_accent {
        comp_theme.accent = rgb_to_hsla(rgb, if view.window_focused { 1.0 } else { 0.45 });
    } else if let Some(tag_color) = resolve_color_tag(tab.color_tag.as_deref(), theme) {
        comp_theme.accent = if view.window_focused {
            tag_color
        } else {
            tag_color.alpha(0.45)
        };
    } else if !view.window_focused {
        comp_theme.accent = rgb_to_hsla(theme.palette.colors.accent, 0.40);
    }

    let leading_icon = match &tab.icon_path {
        Some(path) => IconSource::from(path.clone()),
        None => IconSource::from(IconName::Terminal),
    };

    let select_sink = sink.clone();
    let mid_close_sink = sink.clone();
    let close_sink = sink.clone();

    let mut pill = TabPill::new(
        ElementId::from(("tab-pill", tab_num)),
        tab.title.clone(),
        tab.is_active,
        &comp_theme,
    )
    .icon(leading_icon)
    .close_icon(IconName::Close)
    .close_tooltip_with_shortcut(
        view.i18n.t("core.tooltip.close_tab").into_owned(),
        if cfg!(target_os = "macos") {
            "⌘W"
        } else {
            "Ctrl+Shift+W"
        },
    )
    .animate_enter(true)
    .min_width(116.0)
    .max_width(210.0)
    .height(26.0)
    .motion(*view.motion)
    .on_select(move |window, cx| {
        select_sink(HostAction::SelectTab(tab_id), window, cx);
    })
    .on_close(move |window, cx| {
        close_sink(HostAction::CloseTab(tab_id), window, cx);
    });

    if is_remote || !matches!(tab.connection_state, ConnectionState::Connected) {
        pill = pill.status_color(status_dot_color(&tab.connection_state, theme));
    }

    let badges = ui_extensions.render_tab_badges(tab, view);
    if !badges.is_empty() {
        let mut badge_row = div().flex().items_center().gap(px(4.0));
        for b in badges {
            badge_row = badge_row.child(b);
        }
        pill = pill.badge(badge_row);
    }

    let mut wrap = div()
        .id(ElementId::from(("tab-wrap", tab_num)))
        .relative()
        .flex_shrink_0()
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .on_mouse_down(MouseButton::Middle, move |_ev, window, cx| {
            cx.stop_propagation();
            mid_close_sink(HostAction::CloseTab(tab_id), window, cx);
        })
        .child(pill);

    // Subtle 2px bottom OSC 9;4 progress bar overlay in Core fallback tab strip (P0.3).
    if let Some(prog) = progress.map(TerminalProgressUpdate::clamped)
        && prog.state != TerminalProgressState::Hidden
    {
        let (bar_color, frac) = match prog.state {
            TerminalProgressState::Normal => (
                theme.components.accent,
                f32::from(prog.progress.unwrap_or(0)) / 100.0,
            ),
            TerminalProgressState::Error => (
                theme.components.danger,
                f32::from(prog.progress.unwrap_or(100)) / 100.0,
            ),
            TerminalProgressState::Paused => (
                theme.components.warning,
                f32::from(prog.progress.unwrap_or(50)) / 100.0,
            ),
            TerminalProgressState::Indeterminate => (theme.components.accent, 0.42),
            TerminalProgressState::Hidden => (theme.components.accent, 0.0),
        };
        let fill_pct = (frac.clamp(0.08, 1.0) * 100.0).round() as u8;
        wrap = wrap.child(
            div()
                .absolute()
                .left(px(4.0))
                .right(px(4.0))
                .bottom(px(1.0))
                .h(px(2.0))
                .rounded_full()
                .bg(theme.components.border_subtle.alpha(0.35))
                .overflow_hidden()
                .child(
                    div()
                        .h_full()
                        .w(gpui::relative(f32::from(fill_pct) / 100.0))
                        .rounded_full()
                        .bg(bar_color),
                ),
        );
    }

    wrap.into_any_element()
}

fn render_right_toolbar(
    plugin_items: Vec<AnyElement>,
    always_on_top: bool,
    update_badge: Option<&TitlebarUpdateBadge>,
    view: &WorkspaceRenderView<'_>,
    glass: &GlassTokens,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let hover_bg = glass.control_hover_bg;
    let icon_fg = glass.tab_inactive_text;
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

    if let Some(badge) = update_badge {
        let tone = if badge.ready_to_install {
            Tone::Success
        } else {
            Tone::Accent
        };
        let (badge_bg, badge_fg, badge_border) = theme.components.tone_colors(tone);
        let badge_hover = badge_bg.alpha((badge_bg.a + 0.10).min(0.45));
        let badge_active = badge_bg.alpha((badge_bg.a + 0.16).min(0.55));
        let badge_icon = if badge.ready_to_install {
            IconName::Check
        } else if badge.downloading {
            IconName::RefreshCw
        } else {
            IconName::Download
        };
        let badge_sink = sink.clone();
        let badge_label = badge.label.clone();
        let comp_copy = theme.components;
        let motion_copy = *view.motion;
        let badge_max_w = if vp_w < 840.0 { 96.0 } else { 140.0 };
        row = row.child(with_hover_motion(
            "titlebar-update-badge-hover",
            true,
            view.motion,
            move |hover_t| {
                let cur_bg = lerp_hsla(badge_bg, badge_hover, hover_t);
                div()
                    .id("titlebar-update-badge")
                    .h(px(24.0))
                    .max_w(px(badge_max_w))
                    .px(px(7.0))
                    .mr(px(3.0))
                    .flex_shrink_0()
                    .overflow_hidden()
                    .rounded(px(6.0))
                    .bg(cur_bg)
                    .border_1()
                    .border_color(badge_border)
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .cursor_pointer()
                    .tooltip(TooltipView::for_text(
                        badge_label.clone(),
                        &comp_copy,
                        motion_copy,
                    ))
                    .active(move |s| s.bg(badge_active))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .on_click(move |_ev, window, cx| {
                        badge_sink(
                            HostAction::OpenSettingsTab(
                                crate::core_settings::TAB_ABOUT.to_string(),
                            ),
                            window,
                            cx,
                        );
                    })
                    .child(render_icon(badge_icon, 11.5, badge_fg))
                    .child(
                        div()
                            .min_w(px(0.0))
                            .text_size(px(10.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(badge_fg)
                            .whitespace_nowrap()
                            .truncate()
                            .child(badge_label),
                    )
            },
        ));
    }

    // Core Always-on-Top pin button & Preferences button — ALWAYS visible even in pure Core-only mode.
    let mut settings_theme = theme.components;
    settings_theme.control_hover = hover_bg;
    settings_theme.text_muted = icon_fg;
    let pin_sink = sink.clone();
    let pin_tip = if always_on_top {
        view.i18n.t("core.tooltip.unpin_always_on_top").into_owned()
    } else {
        view.i18n.t("core.tooltip.always_on_top").into_owned()
    };
    row.child(
        div()
            .flex_shrink_0()
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .child(
                IconButton::new("titlebar-always-on-top", IconName::ArrowUp, &settings_theme)
                    .variant(ButtonVariant::Ghost)
                    .box_size(26.0)
                    .icon_size(ICON_SM)
                    .active(always_on_top)
                    .tooltip_with_shortcut(
                        pin_tip,
                        if cfg!(target_os = "macos") {
                            "⌘⌥P"
                        } else {
                            "Ctrl+Alt+P"
                        },
                    )
                    .motion(*view.motion)
                    .on_click(move |window, cx| {
                        pin_sink(
                            HostAction::InvokeCommand(CommandId::new("core.toggle_always_on_top")),
                            window,
                            cx,
                        );
                    }),
            ),
    )
    .child(
        div()
            .flex_shrink_0()
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .child(
                IconButton::new("titlebar-settings", IconName::Settings, &settings_theme)
                    .variant(ButtonVariant::Ghost)
                    .box_size(26.0)
                    .icon_size(ICON_TOOLBAR)
                    .active(view.settings_open)
                    .tooltip_with_shortcut(
                        view.i18n.t("core.tooltip.preferences").into_owned(),
                        if cfg!(target_os = "macos") {
                            "⌘,"
                        } else {
                            "Ctrl+,"
                        },
                    )
                    .motion(*view.motion)
                    .on_click(move |window, cx| {
                        settings_sink(HostAction::ToggleSettings, window, cx);
                    }),
            ),
    )
    .into_any_element()
}

fn render_right_platform_controls(
    theme: &ResolvedTheme,
    glass: &GlassTokens,
    view: &WorkspaceRenderView<'_>,
    window_maximized: bool,
    sink: &HostActionSink,
) -> AnyElement {
    let i18n = view.i18n.as_ref();
    let policy = *view.motion;
    let _ = (i18n, policy, window_maximized);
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
        let active_bg = glass.control_active_bg;
        let close_hover_bg: gpui::Hsla = rgba(0xE81123FF).into();
        let close_active_bg: gpui::Hsla = rgba(0xC50F1FFF).into();
        let icon_fg = if view.window_focused {
            theme.text_muted
        } else {
            theme.text_muted.alpha(0.55)
        };
        let icon_hover_fg = theme.text;
        let max_icon = if window_maximized {
            IconName::Restore
        } else {
            IconName::Maximize
        };

        let comp_copy = theme.components;
        let min_tip = i18n.t("core.tooltip.minimize").into_owned();
        let max_tip = i18n.t("core.tooltip.maximize").into_owned();
        let close_tip = i18n.t("core.tooltip.close_window").into_owned();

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
            .child(with_hover_motion(
                "win-ctrl-min-hover",
                true,
                &policy,
                move |hover_t| {
                    let bg = lerp_hsla(rgba(0x00000000).into(), hover_bg, hover_t);
                    let fg = lerp_hsla(icon_fg, icon_hover_fg, hover_t);
                    div()
                        .id("win-ctrl-min")
                        .w(px(46.0))
                        .h_full()
                        .bg(bg)
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .window_control_area(WindowControlArea::Min)
                        .tooltip(TooltipView::for_text(min_tip, &comp_copy, policy))
                        .active(move |s| s.bg(active_bg))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(move |_ev, window, cx| {
                            min_sink(HostAction::WindowMinimize, window, cx);
                        })
                        .child(render_icon(IconName::Minimize, ICON_SM, fg))
                },
            ))
            .child(with_hover_motion(
                "win-ctrl-max-hover",
                true,
                &policy,
                move |hover_t| {
                    let bg = lerp_hsla(rgba(0x00000000).into(), hover_bg, hover_t);
                    let fg = lerp_hsla(icon_fg, icon_hover_fg, hover_t);
                    div()
                        .id("win-ctrl-max")
                        .w(px(46.0))
                        .h_full()
                        .bg(bg)
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .window_control_area(WindowControlArea::Max)
                        .tooltip(TooltipView::for_text(max_tip, &comp_copy, policy))
                        .active(move |s| s.bg(active_bg))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(move |_ev, window, cx| {
                            max_sink(HostAction::WindowMaximize, window, cx);
                        })
                        .child(render_icon(max_icon, ICON_SM, fg))
                },
            ))
            .child(with_hover_motion(
                "win-ctrl-close-hover",
                true,
                &policy,
                move |hover_t| {
                    let bg = lerp_hsla(rgba(0x00000000).into(), close_hover_bg, hover_t);
                    let fg = lerp_hsla(icon_fg, gpui::white(), hover_t);
                    div()
                        .id("win-ctrl-close")
                        .w(px(46.0))
                        .h_full()
                        .bg(bg)
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .window_control_area(WindowControlArea::Close)
                        .tooltip(TooltipView::for_text(close_tip, &comp_copy, policy))
                        .active(move |s| s.bg(close_active_bg))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(move |_ev, window, cx| {
                            close_sink(HostAction::WindowClose, window, cx);
                        })
                        .child(render_icon(IconName::Close, ICON_SM, fg))
                },
            ))
            .into_any_element()
    }

    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    {
        let min_sink = sink.clone();
        let max_sink = sink.clone();
        let close_sink = sink.clone();
        let hover_bg = glass.control_hover_bg;
        let active_bg = glass.control_active_bg;
        let close_hover_bg = rgb_to_hsla(theme.palette.colors.danger, 0.88);
        let close_active_bg = rgb_to_hsla(theme.palette.colors.danger, 1.0);
        let icon_fg = if view.window_focused {
            theme.text_muted
        } else {
            theme.text_muted.alpha(0.55)
        };
        let icon_hover_fg = theme.text;
        let max_icon = if window_maximized {
            IconName::Restore
        } else {
            IconName::Maximize
        };

        let comp_copy = theme.components;
        let min_tip = i18n.t("core.tooltip.minimize").into_owned();
        let max_tip = i18n.t("core.tooltip.maximize").into_owned();
        let close_tip = i18n.t("core.tooltip.close_window").into_owned();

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
            .child(with_hover_motion(
                "linux-ctrl-min-hover",
                true,
                &policy,
                move |hover_t| {
                    let bg = lerp_hsla(rgba(0x00000000).into(), hover_bg, hover_t);
                    let fg = lerp_hsla(icon_fg, icon_hover_fg, hover_t);
                    div()
                        .id("linux-ctrl-min")
                        .w(px(28.0))
                        .h(px(28.0))
                        .rounded(px(6.0))
                        .bg(bg)
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .window_control_area(WindowControlArea::Min)
                        .tooltip(TooltipView::for_text(min_tip, &comp_copy, policy))
                        .active(move |s| s.bg(active_bg))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(move |_ev, window, cx| {
                            min_sink(HostAction::WindowMinimize, window, cx);
                        })
                        .child(render_icon(IconName::Minimize, ICON_SM, fg))
                },
            ))
            .child(with_hover_motion(
                "linux-ctrl-max-hover",
                true,
                &policy,
                move |hover_t| {
                    let bg = lerp_hsla(rgba(0x00000000).into(), hover_bg, hover_t);
                    let fg = lerp_hsla(icon_fg, icon_hover_fg, hover_t);
                    div()
                        .id("linux-ctrl-max")
                        .w(px(28.0))
                        .h(px(28.0))
                        .rounded(px(6.0))
                        .bg(bg)
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .window_control_area(WindowControlArea::Max)
                        .tooltip(TooltipView::for_text(max_tip, &comp_copy, policy))
                        .active(move |s| s.bg(active_bg))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(move |_ev, window, cx| {
                            max_sink(HostAction::WindowMaximize, window, cx);
                        })
                        .child(render_icon(max_icon, ICON_SM, fg))
                },
            ))
            .child(with_hover_motion(
                "linux-ctrl-close-hover",
                true,
                &policy,
                move |hover_t| {
                    let bg = lerp_hsla(rgba(0x00000000).into(), close_hover_bg, hover_t);
                    let fg = lerp_hsla(icon_fg, gpui::white(), hover_t);
                    div()
                        .id("linux-ctrl-close")
                        .w(px(28.0))
                        .h(px(28.0))
                        .rounded(px(6.0))
                        .bg(bg)
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .window_control_area(WindowControlArea::Close)
                        .tooltip(TooltipView::for_text(close_tip, &comp_copy, policy))
                        .active(move |s| s.bg(close_active_bg))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(move |_ev, window, cx| {
                            close_sink(HostAction::WindowClose, window, cx);
                        })
                        .child(render_icon(IconName::Close, ICON_SM, fg))
                },
            ))
            .into_any_element()
    }
}
