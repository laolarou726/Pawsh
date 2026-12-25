//! Lightweight standalone GPUI window view (`PluginWindowView`) hosting a plugin-contributed
//! workspace view (such as standalone SFTP File Transfer or SSH Tunnels) opened via
//! [`pawsh_plugin_api::HostAction::OpenPluginWindow`].
//!
//! Shares live plugin state, `ServiceRegistry`, theme, and i18n directly with the owning
//! [`PawshWorkbench`] via `WeakEntity<PawshWorkbench>` and observes [`AppSharedContext`] for
//! cross-window UI updates.

use crate::i18n::WorkbenchKey;
use crate::workbench::PawshWorkbench;
use crate::workbench::actions::{CopySelection, PasteClipboard};
use crate::workbench::input::{
    fallback_ime_bounds, render_ime_preedit_overlay, should_delegate_key_down_to_input_handler,
    slice_utf16_range,
};
use crate::workspace_hub::AppSharedContext;
use gpui_kit::{
    AnyElement, Bounds, ClipboardItem, Context, ElementInputHandler, EntityInputHandler,
    FocusHandle, Focusable, InteractiveElement, IntoElement, KeyDownEvent, MouseButton,
    ParentElement, Pixels, Point, Render, Styled, Subscription, UTF16Selection, WeakEntity, Window,
    WindowControlArea, canvas, div, px,
};
#[cfg(not(target_os = "macos"))]
use gpui_kit::{StatefulInteractiveElement, rgba};
use pawsh_components::{Card, EmptyState};
use pawsh_core::{BackdropMode, PluginId, SessionId, global_i18n};
use pawsh_motion::{MotionExt, MotionPolicy, TransitionPreset};
#[cfg(not(target_os = "macos"))]
use pawsh_motion::{lerp_hsla, with_hover_motion};
use pawsh_plugin_api::HostAction;
#[cfg(not(target_os = "macos"))]
use pawsh_ui::components::TooltipView;
use pawsh_ui::icons::IconName;
#[cfg(not(target_os = "macos"))]
use pawsh_ui::icons::{ICON_SM, ICON_TOOLBAR, render_icon};
#[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
use pawsh_ui::theme_runtime::rgb_to_hsla;
use pawsh_ui::theme_runtime::{GlassTokens, ResolvedTheme};
use pawsh_ui::ui_rem;
#[cfg(target_os = "macos")]
use pawsh_ui::window_chrome::MACOS_TRAFFIC_LIGHT_INSET;
#[cfg(not(target_os = "macos"))]
use pawsh_ui::window_chrome::NON_MACOS_LEFT_BRAND_INSET;
use pawsh_ui::window_chrome::{
    TITLEBAR_HEIGHT, apply_surface_backdrop, handle_titlebar_drag_mouse_down,
    render_client_resize_handles, toggle_window_maximize,
};
use pawsh_ui::{AcrylicBackdrop, AcrylicSurfaceKind, I18nUiExt, WhenExt, host_action_sink};
use std::ops::Range;

/// Standalone window mounting a plugin's `UiPlugin::render_workspace_view` full-bleed.
pub struct PluginWindowView {
    owner: WeakEntity<PawshWorkbench>,
    plugin_id: PluginId,
    view_id: String,
    title: String,
    bound_session: Option<SessionId>,
    last_backdrop: Option<BackdropMode>,
    focus_handle: FocusHandle,
    ime_marked_text: String,
    ime_marked_selected_utf16: Range<usize>,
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
            ime_marked_text: String::new(),
            ime_marked_selected_utf16: 0..0,
            _global_sub: global_sub,
            _owner_sub: owner_sub,
        }
    }

    /// Returns the plugin ID that owns this standalone workspace window.
    #[inline]
    #[must_use]
    pub fn plugin_id(&self) -> &PluginId {
        &self.plugin_id
    }

    fn act_copy(&mut self, _: &CopySelection, window: &mut Window, cx: &mut Context<Self>) {
        let owner = self.owner.clone();
        let plugin_id = self.plugin_id.clone();
        let mut copied: Option<String> = None;
        let _ = owner.update(cx, |wb, cx| {
            copied = wb.with_render_view(window, cx, |ui_ext, view, _window, _cx| {
                ui_ext.handle_copy_for_plugin(&plugin_id, view)
            });
        });
        if let Some(text) = copied
            && !text.is_empty()
        {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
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
        if should_delegate_key_down_to_input_handler(event) {
            return;
        }
        let ks = event.keystroke.clone();
        if !self.ime_marked_text.is_empty() && ks.key == "escape" {
            self.ime_marked_text.clear();
            self.ime_marked_selected_utf16 = 0..0;
            cx.stop_propagation();
            cx.notify();
            return;
        }
        let owner = self.owner.clone();
        let plugin_id = self.plugin_id.clone();
        let mut was_handled = false;
        let _ = owner.update(cx, |wb, cx| {
            let handled = wb.with_render_view(window, cx, |ui_ext, view, window, cx| {
                ui_ext.handle_key_down_for_plugin(&plugin_id, &ks, view, window, cx)
            });
            if let Some(actions) = handled {
                was_handled = true;
                wb.dispatch_host_actions(actions, window, cx);
            }
        });
        if was_handled {
            cx.stop_propagation();
        }
        cx.notify();
    }
}

impl EntityInputHandler for PluginWindowView {
    fn accepts_text_input(&self, _window: &mut Window, _cx: &mut Context<Self>) -> bool {
        true
    }

    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let (clamped, sliced) = slice_utf16_range(&self.ime_marked_text, range_utf16);
        *adjusted_range = Some(clamped);
        Some(sliced)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let range = if self.ime_marked_text.is_empty() {
            0..0
        } else {
            self.ime_marked_selected_utf16.clone()
        };
        Some(UTF16Selection {
            range,
            reversed: false,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        (!self.ime_marked_text.is_empty()).then(|| 0..self.ime_marked_text.encode_utf16().count())
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if !self.ime_marked_text.is_empty() {
            self.ime_marked_text.clear();
            self.ime_marked_selected_utf16 = 0..0;
            cx.notify();
        }
    }

    fn replace_text_in_range(
        &mut self,
        _range_utf16: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let had_marked = !self.ime_marked_text.is_empty();
        self.ime_marked_text.clear();
        self.ime_marked_selected_utf16 = 0..0;
        if text.is_empty() {
            if had_marked {
                cx.notify();
            }
            return;
        }
        let owner = self.owner.clone();
        let plugin_id = self.plugin_id.clone();
        let _ = owner.update(cx, |wb, cx| {
            let handled = wb.with_render_view(window, cx, |ui_ext, view, _window, _cx| {
                ui_ext.handle_text_input_for_plugin(&plugin_id, text, view)
            });
            if let Some(actions) = handled {
                wb.dispatch_host_actions(actions, window, cx);
            }
        });
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ime_marked_text.clear();
        self.ime_marked_text.push_str(new_text);
        let len_u16 = self.ime_marked_text.encode_utf16().count();
        self.ime_marked_selected_utf16 = new_selected_range_utf16.map_or(len_u16..len_u16, |r| {
            let start = r.start.min(len_u16);
            let end = r.end.min(len_u16).max(start);
            start..end
        });
        window.invalidate_character_coordinates();
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        Some(fallback_ime_bounds(element_bounds))
    }

    fn character_index_for_point(
        &mut self,
        _point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.ime_marked_text.encode_utf16().count())
    }
}

impl Focusable for PluginWindowView {
    fn focus_handle(&self, _cx: &gpui_kit::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for PluginWindowView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.focus_handle.is_focused(window) {
            self.focus_handle.focus(window, cx);
        }
        let ui_scale = cx.try_global::<AppSharedContext>().map_or(1.0, |s| {
            pawsh_config::UiSettings::clamp_ui_scale(s.shared_ui_scale)
        });
        let target_rem = px(pawsh_ui::BASE_UI_REM_PX * ui_scale);
        if window.rem_size() != target_rem {
            window.set_rem_size(target_rem);
        }
        let owner_weak = self.owner.clone();
        let plugin_id = self.plugin_id.clone();
        let view_id = self.view_id.clone();
        let bound_session = self.bound_session;
        let this_weak = cx.weak_entity();

        let sink = host_action_sink(move |action, window, cx| {
            let owner_weak = owner_weak.clone();
            let this_weak = this_weak.clone();
            window.defer(cx, move |window, cx| {
                match action {
                    HostAction::WindowMinimize => {
                        window.minimize_window();
                        return;
                    }
                    HostAction::WindowMaximize => {
                        toggle_window_maximize(window);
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
        let policy = MotionPolicy::from_cx(cx);
        if self.last_backdrop != Some(mode) {
            apply_surface_backdrop(window, &theme.surface_style, theme.palette.is_light);
            pawsh_ui::sync_gpui_kit_theme(&theme, Some(policy), cx);
            pawsh_ui::sync_root_backdrop_deferred(
                mode == BackdropMode::Opaque,
                theme.window_bg,
                window,
                cx,
            );
            self.last_backdrop = Some(mode);
        }

        let glass = GlassTokens::from_theme(&theme);
        let titlebar = render_standalone_titlebar(
            &self.title,
            window.is_window_active(),
            window.is_maximized(),
            &theme,
            &glass,
            policy,
        );

        let body = content.unwrap_or_else(|| {
            let i18n = global_i18n().snapshot();
            let msg = i18n.msg_shared(WorkbenchKey::PluginViewUnavailable);
            let close_label = i18n.msg_shared(WorkbenchKey::TooltipCloseWindow);
            div()
                .size_full()
                .bg(theme.window_bg)
                .p(px(24.0))
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div().w_full().max_w(ui_rem(360.0)).child(
                        Card::new(&theme.components)
                            .padding(16.0)
                            .motion(policy)
                            .child(
                                EmptyState::new(msg, &theme.components)
                                    .icon(IconName::Puzzle)
                                    .motion(policy)
                                    .action(close_label, |window, _cx| {
                                        window.remove_window();
                                    }),
                            ),
                    ),
                )
                .into_any_element()
        });
        let revealed_body = div()
            .size_full()
            .flex()
            .flex_col()
            .child(body)
            .motion_enter("plugin-window-reveal", &policy, TransitionPreset::Fade);

        let ime_entity = cx.entity();
        let ime_focus = self.focus_handle.clone();
        let ime_bridge = canvas(
            |_, _, _| {},
            move |bounds, (), window, cx| {
                window.handle_input(&ime_focus, ElementInputHandler::new(bounds, ime_entity), cx);
            },
        )
        .absolute()
        .inset_0();
        let preedit_overlay = (!self.ime_marked_text.is_empty()).then(|| {
            render_ime_preedit_overlay(&self.ime_marked_text, None, window.viewport_size(), &theme)
        });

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
            .when_some(
                pawsh_ui::resolve_ui_font(window.text_system()),
                Styled::font,
            )
            .on_key_down(cx.listener(Self::on_key_down))
            .on_action(cx.listener(Self::act_copy))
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
            .when_some(preedit_overlay, ParentElement::child)
            .child(ime_bridge)
            .children(render_client_resize_handles(window))
    }
}

fn render_standalone_titlebar(
    title: &str,
    window_focused: bool,
    window_maximized: bool,
    theme: &ResolvedTheme,
    glass: &GlassTokens,
    policy: MotionPolicy,
) -> AnyElement {
    let i18n = global_i18n().snapshot();
    let _ = (&i18n, policy, window_maximized);
    let title_fg = if window_focused {
        theme.text
    } else {
        theme.text_muted
    };
    let mut bar = div()
        .id("plugin-win-titlebar")
        .relative()
        .h(ui_rem(TITLEBAR_HEIGHT))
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
                    .text_size(ui_rem(12.5))
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .text_color(title_fg)
                    .whitespace_nowrap()
                    .truncate()
                    .child(title.to_string()),
            ),
    );

    #[cfg(target_os = "windows")]
    {
        let hover_bg = glass.control_hover_bg;
        let active_bg = glass.control_active_bg;
        let close_hover_bg: gpui_kit::Hsla = rgba(0xE81123FF).into();
        let close_active_bg: gpui_kit::Hsla = rgba(0xC50F1FFF).into();
        let icon_fg = if window_focused {
            theme.text_muted
        } else {
            theme.text_muted.alpha(0.55)
        };
        let icon_hover_fg = theme.text;
        let max_icon = if window_maximized {
            IconName::Restore
        } else {
            IconName::WindowMaximize
        };

        let comp_copy = theme.components;
        let min_tip = i18n.msg_shared(WorkbenchKey::TooltipMinimize);
        let max_tip = i18n.msg_shared(WorkbenchKey::TooltipMaximize);
        let close_tip = i18n.msg_shared(WorkbenchKey::TooltipCloseWindow);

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
                .child(with_hover_motion(
                    "plugin-win-min-hover",
                    true,
                    &policy,
                    move |hover_t| {
                        let bg = lerp_hsla(rgba(0x00000000).into(), hover_bg, hover_t);
                        let fg = lerp_hsla(icon_fg, icon_hover_fg, hover_t);
                        div()
                            .id("plugin-win-min")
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
                            .on_click(|_, window, _| window.minimize_window())
                            .child(render_icon(IconName::Minimize, ICON_SM, fg))
                    },
                ))
                .child(with_hover_motion(
                    "plugin-win-max-hover",
                    true,
                    &policy,
                    move |hover_t| {
                        let bg = lerp_hsla(rgba(0x00000000).into(), hover_bg, hover_t);
                        let fg = lerp_hsla(icon_fg, icon_hover_fg, hover_t);
                        div()
                            .id("plugin-win-max")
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
                            .on_click(|_, window, _| toggle_window_maximize(window))
                            .child(render_icon(max_icon, ICON_SM, fg))
                    },
                ))
                .child(with_hover_motion(
                    "plugin-win-close-hover",
                    true,
                    &policy,
                    move |hover_t| {
                        let bg = lerp_hsla(rgba(0x00000000).into(), close_hover_bg, hover_t);
                        let fg = lerp_hsla(icon_fg, gpui_kit::white(), hover_t);
                        div()
                            .id("plugin-win-close")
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
                            .on_click(|_, window, _| window.remove_window())
                            .child(render_icon(IconName::Close, ICON_SM, fg))
                    },
                )),
        );
    }

    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    {
        let hover_bg = glass.control_hover_bg;
        let active_bg = glass.control_active_bg;
        let close_hover_bg = rgb_to_hsla(theme.palette.colors.danger, 0.88);
        let close_active_bg = rgb_to_hsla(theme.palette.colors.danger, 1.0);
        let icon_fg = if window_focused {
            theme.text_muted
        } else {
            theme.text_muted.alpha(0.55)
        };
        let icon_hover_fg = theme.text;
        let max_icon = if window_maximized {
            IconName::Restore
        } else {
            IconName::WindowMaximize
        };

        let comp_copy = theme.components;
        let min_tip = i18n.msg_shared(WorkbenchKey::TooltipMinimize);
        let max_tip = i18n.msg_shared(WorkbenchKey::TooltipMaximize);
        let close_tip = i18n.msg_shared(WorkbenchKey::TooltipCloseWindow);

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
                .child(with_hover_motion(
                    "plugin-win-min-hover",
                    true,
                    &policy,
                    move |hover_t| {
                        let bg = lerp_hsla(rgba(0x00000000).into(), hover_bg, hover_t);
                        let fg = lerp_hsla(icon_fg, icon_hover_fg, hover_t);
                        div()
                            .id("plugin-win-min")
                            .w(ui_rem(28.0))
                            .h(ui_rem(28.0))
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
                            .on_click(|_, window, _| window.minimize_window())
                            .child(render_icon(IconName::Minimize, ICON_SM, fg))
                    },
                ))
                .child(with_hover_motion(
                    "plugin-win-max-hover",
                    true,
                    &policy,
                    move |hover_t| {
                        let bg = lerp_hsla(rgba(0x00000000).into(), hover_bg, hover_t);
                        let fg = lerp_hsla(icon_fg, icon_hover_fg, hover_t);
                        div()
                            .id("plugin-win-max")
                            .w(ui_rem(28.0))
                            .h(ui_rem(28.0))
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
                            .on_click(|_, window, _| toggle_window_maximize(window))
                            .child(render_icon(max_icon, ICON_SM, fg))
                    },
                ))
                .child(with_hover_motion(
                    "plugin-win-close-hover",
                    true,
                    &policy,
                    move |hover_t| {
                        let bg = lerp_hsla(rgba(0x00000000).into(), close_hover_bg, hover_t);
                        let fg = lerp_hsla(icon_fg, gpui_kit::white(), hover_t);
                        div()
                            .id("plugin-win-close")
                            .w(ui_rem(28.0))
                            .h(ui_rem(28.0))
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
                            .on_click(|_, window, _| window.remove_window())
                            .child(render_icon(IconName::Close, ICON_SM, fg))
                    },
                )),
        );
    }

    bar.into_any_element()
}
