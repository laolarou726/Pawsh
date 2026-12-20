//! Lightweight standalone GPUI window view (`PluginWindowView`) hosting a plugin-contributed
//! workspace view (such as standalone SFTP File Transfer or SSH Tunnels) opened via
//! [`pawsh_plugin_api::HostAction::OpenPluginWindow`].
//!
//! Shares live plugin state, `ServiceRegistry`, theme, and i18n directly with the owning
//! [`PawshWorkbench`] via `WeakEntity<PawshWorkbench>` and observes [`AppSharedContext`] for
//! cross-window UI updates.

use crate::workbench::PawshWorkbench;
use crate::workbench::actions::PasteClipboard;
use crate::workspace_hub::AppSharedContext;
use gpui::{
    AnyElement, Context, FocusHandle, Focusable, InteractiveElement, IntoElement, KeyDownEvent,
    MouseButton, ParentElement, Render, StatefulInteractiveElement, Styled, Subscription,
    WeakEntity, Window, WindowControlArea, div, px, rgba,
};
use pawsh_core::{BackdropMode, PluginId, SessionId, global_i18n};
use pawsh_motion::{MotionExt, MotionPolicy, TransitionPreset};
use pawsh_plugin_api::HostAction;
use pawsh_ui::components::TooltipView;
use pawsh_ui::icons::{ICON_SM, ICON_TOOLBAR, IconName, render_icon};
#[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
use pawsh_ui::theme_runtime::rgb_to_hsla;
use pawsh_ui::theme_runtime::{GlassTokens, ResolvedTheme};
#[cfg(target_os = "macos")]
use pawsh_ui::window_chrome::MACOS_TRAFFIC_LIGHT_INSET;
#[cfg(not(target_os = "macos"))]
use pawsh_ui::window_chrome::NON_MACOS_LEFT_BRAND_INSET;
use pawsh_ui::window_chrome::{
    TITLEBAR_HEIGHT, apply_surface_backdrop, handle_titlebar_drag_mouse_down,
    render_client_resize_handles,
};
use pawsh_ui::{AcrylicBackdrop, AcrylicSurfaceKind, WhenExt, host_action_sink};

/// Standalone window mounting a plugin's `UiPlugin::render_workspace_view` full-bleed.
pub struct PluginWindowView {
    owner: WeakEntity<PawshWorkbench>,
    plugin_id: PluginId,
    view_id: String,
    title: String,
    bound_session: Option<SessionId>,
    last_backdrop: Option<BackdropMode>,
    focus_handle: FocusHandle,
    _global_sub: Subscription,
    _owner_sub: Option<Subscription>,
}

impl PluginWindowView {
    pub fn new(
        owner: WeakEntity<PawshWorkbench>,
        plugin_id: PluginId,
        view_id: String,
        title: String,
        bound_session: Option<SessionId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);

        let global_sub = cx.observe_global::<AppSharedContext>(|_this, cx| {
            cx.notify();
        });
        let owner_sub = owner
            .upgrade()
            .map(|entity| cx.observe(&entity, |_this, _owner, cx| cx.notify()));

        Self {
            owner,
            plugin_id,
            view_id,
            title,
            bound_session,
            last_backdrop: None,
            focus_handle,
            _global_sub: global_sub,
            _owner_sub: owner_sub,
        }
    }

    fn act_paste(&mut self, _: &PasteClipboard, window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) else {
            return;
        };
        if text.is_empty() {
            return;
        }
        let owner = self.owner.clone();
        let plugin_id = self.plugin_id.clone();
        let _ = owner.update(cx, |wb, cx| {
            let handled = wb.with_render_view(window, cx, |ui_ext, view, _window, _cx| {
                ui_ext.handle_paste_for_plugin(&plugin_id, &text, view)
            });
            if let Some(actions) = handled {
                wb.dispatch_host_actions(actions, window, cx);
            }
        });
        cx.notify();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = event.keystroke.clone();
        let owner = self.owner.clone();
        let plugin_id = self.plugin_id.clone();
        let _ = owner.update(cx, |wb, cx| {
            let handled = wb.with_render_view(window, cx, |ui_ext, view, window, cx| {
                ui_ext.handle_key_down_for_plugin(&plugin_id, &ks, view, window, cx)
            });
            if let Some(actions) = handled {
                wb.dispatch_host_actions(actions, window, cx);
            }
        });
        cx.notify();
    }
}

impl Focusable for PluginWindowView {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for PluginWindowView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let owner_weak = self.owner.clone();
        let plugin_id = self.plugin_id.clone();
        let view_id = self.view_id.clone();
        let bound_session = self.bound_session;
        let this_weak = cx.weak_entity();

        let sink = host_action_sink(move |action, window, cx| {
            match action {
                HostAction::WindowMinimize => {
                    window.minimize_window();
                    return;
                }
                HostAction::WindowMaximize => {
                    window.zoom_window();
                    return;
                }
                HostAction::WindowClose => {
                    window.remove_window();
                    return;
                }
                other => {
                    let _ = owner_weak.update(cx, |wb, cx| {
                        wb.dispatch_host_action(other, window, cx);
                    });
                }
            }
            let _ = this_weak.update(cx, |_, cx| cx.notify());
        });

        let (theme, content): (std::sync::Arc<ResolvedTheme>, Option<AnyElement>) =
            self.owner.upgrade().map_or_else(
                || (ResolvedTheme::core_default(), None),
                |wb_entity| {
                    let wb = wb_entity.read(cx);
                    let theme = std::sync::Arc::clone(&wb.theme);
                    let el = wb.render_plugin_workspace_view_readonly(
                        &plugin_id,
                        &view_id,
                        bound_session,
                        window,
                        cx,
                        &sink,
                    );
                    (theme, el)
                },
            );

        let mode = theme.surface_style.backdrop_mode;
        if self.last_backdrop != Some(mode) {
            apply_surface_backdrop(window, &theme.surface_style, theme.palette.is_light);
            self.last_backdrop = Some(mode);
        }

        let glass = GlassTokens::from_theme(&theme);
        let policy = MotionPolicy::from_cx(cx);
        let titlebar = render_standalone_titlebar(&self.title, &theme, &glass, policy);

        let body = content.unwrap_or_else(|| {
            let msg = global_i18n().t("core.plugin_view.unavailable").into_owned();
            div()
                .size_full()
                .bg(theme.window_bg)
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(13.0))
                .text_color(theme.text_muted)
                .child(msg)
                .into_any_element()
        });
        let revealed_body = div().size_full().child(body).motion_enter(
            "plugin-window-reveal",
            &policy,
            TransitionPreset::Fade,
        );

        div()
            .id("pawsh-plugin-window-root")
            .track_focus(&self.focus_handle)
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .overflow_hidden()
            .when(mode == BackdropMode::Opaque, |d| d.bg(theme.window_bg))
            .text_color(theme.text)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_action(cx.listener(Self::act_paste))
            .child(titlebar)
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .min_h(px(0.0))
                    .w_full()
                    .overflow_hidden()
                    .child(revealed_body),
            )
            .children(render_client_resize_handles(window))
    }
}

fn render_standalone_titlebar(
    title: &str,
    theme: &ResolvedTheme,
    glass: &GlassTokens,
    policy: MotionPolicy,
) -> AnyElement {
    let i18n = global_i18n().snapshot();
    let _ = (&i18n, policy);
    let mut bar = div()
        .id("plugin-win-titlebar")
        .relative()
        .h(px(TITLEBAR_HEIGHT))
        .w_full()
        .overflow_hidden()
        .flex()
        .flex_row()
        .items_center()
        .bg(glass.titlebar_bg)
        .border_b_1()
        .border_color(glass.divider)
        .on_mouse_down(MouseButton::Left, |ev, window, _| {
            handle_titlebar_drag_mouse_down(ev, window);
        })
        .child(AcrylicBackdrop::new(
            AcrylicSurfaceKind::DockedPanel,
            glass.titlebar_bg,
            &theme.components,
        ));

    #[cfg(target_os = "macos")]
    {
        bar = bar.child(
            div()
                .w(px(MACOS_TRAFFIC_LIGHT_INSET))
                .h_full()
                .flex_shrink_0()
                .window_control_area(WindowControlArea::Drag),
        );
    }

    #[cfg(not(target_os = "macos"))]
    {
        bar = bar.child(
            div()
                .w(px(NON_MACOS_LEFT_BRAND_INSET))
                .h_full()
                .flex_shrink_0()
                .pl(px(10.0))
                .pr(px(8.0))
                .flex()
                .items_center()
                .justify_center()
                .window_control_area(WindowControlArea::Drag)
                .child(render_icon(IconName::Pawsh, ICON_TOOLBAR, theme.accent)),
        );
    }

    bar = bar.child(
        div()
            .flex_1()
            .min_w(px(0.0))
            .h_full()
            .overflow_hidden()
            .flex()
            .items_center()
            .px(px(6.0))
            .window_control_area(WindowControlArea::Drag)
            .child(
                div()
                    .w_full()
                    .min_w(px(0.0))
                    .text_size(px(12.5))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme.text)
                    .whitespace_nowrap()
                    .truncate()
                    .child(title.to_string()),
            ),
    );

    #[cfg(target_os = "windows")]
    {
        let hover_bg = glass.control_hover_bg;
        let close_hover_bg: gpui::Hsla = rgba(0xE81123FF).into();
        let icon_fg = theme.text_muted;

        bar = bar.child(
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
                        .id("plugin-win-min")
                        .w(px(46.0))
                        .h_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .window_control_area(WindowControlArea::Min)
                        .tooltip(TooltipView::for_text(
                            i18n.t("core.tooltip.minimize").into_owned(),
                            &theme.components,
                            policy,
                        ))
                        .hover(move |s| s.bg(hover_bg))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(|_, window, _| window.minimize_window())
                        .child(render_icon(IconName::Minimize, ICON_SM, icon_fg)),
                )
                .child(
                    div()
                        .id("plugin-win-max")
                        .w(px(46.0))
                        .h_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .window_control_area(WindowControlArea::Max)
                        .tooltip(TooltipView::for_text(
                            i18n.t("core.tooltip.maximize").into_owned(),
                            &theme.components,
                            policy,
                        ))
                        .hover(move |s| s.bg(hover_bg))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(|_, window, _| window.zoom_window())
                        .child(render_icon(IconName::Maximize, ICON_SM, icon_fg)),
                )
                .child(
                    div()
                        .id("plugin-win-close")
                        .group("plugin-win-close-grp")
                        .w(px(46.0))
                        .h_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .window_control_area(WindowControlArea::Close)
                        .tooltip(TooltipView::for_text(
                            i18n.t("core.tooltip.close_window").into_owned(),
                            &theme.components,
                            policy,
                        ))
                        .hover(move |s| s.bg(close_hover_bg))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(|_, window, _| window.remove_window())
                        .child(
                            render_icon(IconName::Close, ICON_SM, icon_fg)
                                .group_hover("plugin-win-close-grp", |s| {
                                    s.text_color(gpui::white())
                                }),
                        ),
                ),
        );
    }

    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    {
        let hover_bg = glass.control_hover_bg;
        let close_hover_bg = rgb_to_hsla(theme.palette.colors.danger, 0.88);
        let icon_fg = theme.text_muted;

        bar = bar.child(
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
                        .id("plugin-win-min")
                        .w(px(28.0))
                        .h(px(28.0))
                        .rounded(px(6.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .window_control_area(WindowControlArea::Min)
                        .tooltip(TooltipView::for_text(
                            i18n.t("core.tooltip.minimize").into_owned(),
                            &theme.components,
                            policy,
                        ))
                        .hover(move |s| s.bg(hover_bg))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(|_, window, _| window.minimize_window())
                        .child(render_icon(IconName::Minimize, ICON_SM, icon_fg)),
                )
                .child(
                    div()
                        .id("plugin-win-max")
                        .w(px(28.0))
                        .h(px(28.0))
                        .rounded(px(6.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .window_control_area(WindowControlArea::Max)
                        .tooltip(TooltipView::for_text(
                            i18n.t("core.tooltip.maximize").into_owned(),
                            &theme.components,
                            policy,
                        ))
                        .hover(move |s| s.bg(hover_bg))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(|_, window, _| window.zoom_window())
                        .child(render_icon(IconName::Maximize, ICON_SM, icon_fg)),
                )
                .child(
                    div()
                        .id("plugin-win-close")
                        .group("plugin-win-close-grp")
                        .w(px(28.0))
                        .h(px(28.0))
                        .rounded(px(6.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .window_control_area(WindowControlArea::Close)
                        .tooltip(TooltipView::for_text(
                            i18n.t("core.tooltip.close_window").into_owned(),
                            &theme.components,
                            policy,
                        ))
                        .hover(move |s| s.bg(close_hover_bg))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(|_, window, _| window.remove_window())
                        .child(
                            render_icon(IconName::Close, ICON_SM, icon_fg)
                                .group_hover("plugin-win-close-grp", |s| {
                                    s.text_color(gpui::white())
                                }),
                        ),
                ),
        );
    }

    bar.into_any_element()
}
