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
use pawsh_components::{Card, EmptyState};
use pawsh_core::{BackdropMode, PluginId, SessionId, global_i18n};
use pawsh_motion::{MotionExt, MotionPolicy, TransitionPreset};
use pawsh_plugin_api::HostAction;
use pawsh_ui::icons::IconName;
#[cfg(not(target_os = "macos"))]
use pawsh_ui::icons::{ICON_TOOLBAR, render_icon};
use pawsh_ui::theme_runtime::ResolvedTheme;
use pawsh_ui::ui_rem;
#[cfg(target_os = "macos")]
use pawsh_ui::window_chrome::MACOS_TRAFFIC_LIGHT_INSET;
#[cfg(not(target_os = "macos"))]
use pawsh_ui::window_chrome::NON_MACOS_LEFT_BRAND_INSET;
use pawsh_ui::window_chrome::{
    BackdropSurfaceKey, ChromeMetrics, WindowControls, apply_opaque_surface,
    apply_surface_backdrop_with_tier, handle_titlebar_drag_mouse_down,
    render_client_resize_handles, toggle_window_maximize,
};
use pawsh_ui::{
    AcrylicBackdrop, AcrylicSurfaceKind, BackdropQualityTier, I18nUiExt, UiScale, WhenExt,
    host_action_sink,
};
use std::ops::Range;

/// Standalone window mounting a plugin's `UiPlugin::render_workspace_view` full-bleed.
pub struct PluginWindowView {
    owner: WeakEntity<PawshWorkbench>,
    plugin_id: PluginId,
    view_id: String,
    title: String,
    bound_session: Option<SessionId>,
    last_surface_key: Option<BackdropSurfaceKey>,
    last_shared_revs: (u64, u64, u64),
    last_owner_rev: u64,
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

        let initial_shared_revs = cx.try_global::<AppSharedContext>().map_or((0, 0, 0), |s| {
            (
                s.appearance_revision,
                s.locale_revision,
                s.plugin_config_revision,
            )
        });
        let initial_owner_rev = owner
            .upgrade()
            .map_or(0, |entity| entity.read(cx).plugin_window_revision());

        // Filter global updates to appearance/locale/plugin-config revisions so tab drags,
        // recent-workspace saves, and unrelated workbench churn never repaint detached windows.
        let global_sub = cx.observe_global::<AppSharedContext>(|this, cx| {
            let next = cx.try_global::<AppSharedContext>().map_or((0, 0, 0), |s| {
                (
                    s.appearance_revision,
                    s.locale_revision,
                    s.plugin_config_revision,
                )
            });
            if next != this.last_shared_revs {
                this.last_shared_revs = next;
                cx.notify();
            }
        });
        // Gate owner notifications on `plugin_window_revision` so hovering chrome, cursor blinks,
        // or 2s telemetry ticks on the main workbench never trigger detached window repaints.
        let owner_sub = owner.upgrade().map(|entity| {
            cx.observe(&entity, |this, owner, cx| {
                let next_rev = owner.read(cx).plugin_window_revision();
                if next_rev != this.last_owner_rev {
                    this.last_owner_rev = next_rev;
                    cx.notify();
                }
            })
        });

        Self {
            owner,
            plugin_id,
            view_id,
            title,
            bound_session,
            last_surface_key: None,
            last_shared_revs: initial_shared_revs,
            last_owner_rev: initial_owner_rev,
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
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        if let Some(rect) = pawsh_components::focused_text_input_ime_rect(window, cx)
            && rect.size.height > px(0.0)
            && rect.size.width > px(0.0)
        {
            return Some(rect);
        }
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
        let ui_scale = cx
            .try_global::<AppSharedContext>()
            .map_or_else(UiScale::default, |s| UiScale::new(s.shared_ui_scale));
        ui_scale.apply_to_window(window);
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
                    let theme = std::sync::Arc::clone(&wb.chrome.theme);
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

        let mode = if theme.palette.high_contrast {
            BackdropMode::Opaque
        } else {
            theme.surface_style.backdrop_mode
        };
        let policy = MotionPolicy::from_cx(cx);
        let tier = BackdropQualityTier::from_policy(&policy, theme.palette.high_contrast);
        let surface_key = BackdropSurfaceKey {
            mode,
            is_light: theme.palette.is_light,
            tier,
        };
        if self.last_surface_key != Some(surface_key) {
            if theme.palette.high_contrast {
                apply_opaque_surface(window);
            } else {
                let _ = apply_surface_backdrop_with_tier(
                    window,
                    &theme.surface_style,
                    theme.palette.is_light,
                    tier,
                );
            }
            pawsh_ui::sync_gpui_kit_theme(&theme, Some(policy), cx);
            pawsh_ui::sync_root_backdrop_deferred(
                mode == BackdropMode::Opaque,
                theme.window_bg,
                window,
                cx,
            );
            self.last_surface_key = Some(surface_key);
        }

        let titlebar = render_standalone_titlebar(
            &self.title,
            window.is_window_active(),
            window.is_maximized(),
            &theme,
            policy,
        );

        let body = content.unwrap_or_else(|| {
            let i18n = global_i18n().snapshot();
            let msg = i18n.msg_shared(WorkbenchKey::PluginViewUnavailable);
            let close_label = i18n.msg_shared(WorkbenchKey::TooltipCloseWindow);
            div()
                .size_full()
                .bg(theme.window_bg)
                .p(ui_rem(24.0))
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

        let ime_frame_start = canvas(
            |_, window, cx| pawsh_components::begin_window_ime_caret_frame(window, cx),
            |_, (), _, _| {},
        )
        .absolute()
        .w(px(0.0))
        .h(px(0.0));
        let ime_entity = cx.entity();
        let ime_focus = self.focus_handle.clone();
        let ime_bridge = canvas(
            |_, window, cx| {
                pawsh_components::finish_window_ime_caret_frame(window, cx);
            },
            move |bounds, (), window, cx| {
                window.handle_input(&ime_focus, ElementInputHandler::new(bounds, ime_entity), cx);
            },
        )
        .absolute()
        .inset_0();
        let preedit_overlay = (!self.ime_marked_text.is_empty()).then(|| {
            let anchor = pawsh_components::focused_text_input_ime_rect(window, cx)
                .filter(|r| r.size.height > px(0.0) && r.size.width > px(0.0));
            render_ime_preedit_overlay(
                &self.ime_marked_text,
                anchor,
                window.viewport_size(),
                &theme,
            )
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
            .child(ime_frame_start)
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
    policy: MotionPolicy,
) -> AnyElement {
    let i18n = global_i18n().snapshot();
    let cm = ChromeMetrics::for_compact(theme.components.compact);
    let title_fg = if window_focused {
        theme.text
    } else {
        theme.text_muted
    };
    let mut bar = div()
        .id("plugin-win-titlebar")
        .relative()
        .h(ui_rem(cm.titlebar_h))
        .w_full()
        .overflow_hidden()
        .flex()
        .flex_row()
        .items_center()
        .bg(theme.titlebar_bg)
        .border_b_1()
        .border_color(theme.divider_hairline)
        .on_mouse_down(MouseButton::Left, |ev, window, _| {
            handle_titlebar_drag_mouse_down(ev, window);
        })
        .child(AcrylicBackdrop::new(
            AcrylicSurfaceKind::DockedPanel,
            theme.titlebar_bg,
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
                .w(ui_rem(NON_MACOS_LEFT_BRAND_INSET))
                .h_full()
                .flex_shrink_0()
                .pl(ui_rem(10.0))
                .pr(ui_rem(8.0))
                .flex()
                .items_center()
                .justify_center()
                .window_control_area(WindowControlArea::Drag)
                .child(render_icon(IconName::Pawsh, ICON_TOOLBAR, theme.accent)),
        );
    }

    bar = bar
        .child(
            div()
                .flex_1()
                .min_w(ui_rem(0.0))
                .h_full()
                .overflow_hidden()
                .flex()
                .items_center()
                .px(ui_rem(6.0))
                .window_control_area(WindowControlArea::Drag)
                .child(
                    div()
                        .w_full()
                        .min_w(ui_rem(0.0))
                        .text_size(ui_rem(12.5))
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .text_color(title_fg)
                        .whitespace_nowrap()
                        .truncate()
                        .child(title.to_string()),
                ),
        )
        .child(
            WindowControls::new("plugin-win", theme)
                .window_focused(window_focused)
                .window_maximized(window_maximized)
                .compact(theme.components.compact)
                .minimize_tooltip(i18n.msg_shared(WorkbenchKey::TooltipMinimize))
                .maximize_tooltip(i18n.msg_shared(WorkbenchKey::TooltipMaximize))
                .close_tooltip(i18n.msg_shared(WorkbenchKey::TooltipCloseWindow))
                .motion(policy),
        );

    bar.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{AppContext as _, point, size};
    use pawsh_components::{ControlSize, TextInput};
    use pawsh_plugin_api::PluginCapabilities;
    use pawsh_ui::{HostActionSink, UiPlugin, WorkspaceRenderView};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    struct StandaloneImeTestPlugin {
        input_focused: Arc<AtomicBool>,
    }

    impl UiPlugin for StandaloneImeTestPlugin {
        fn id(&self) -> PluginId {
            PluginId::from("pawsh.test.standalone_ime")
        }

        fn capabilities(&self) -> PluginCapabilities {
            PluginCapabilities::WORKSPACE_VIEW
        }

        fn render_workspace_view(
            &self,
            _view_id: &str,
            _bound_session: Option<SessionId>,
            view: &WorkspaceRenderView<'_>,
            _sink: &HostActionSink,
        ) -> Option<AnyElement> {
            let focused = self.input_focused.load(Ordering::Acquire);
            Some(
                div()
                    .size_full()
                    .pt(px(180.0))
                    .pl(px(140.0))
                    .child(
                        div().w(px(260.0)).child(
                            TextInput::new("standalone-ime-input", "hello", &view.theme.components)
                                .focused(focused)
                                .size(ControlSize::Sm)
                                .motion(MotionPolicy::instant()),
                        ),
                    )
                    .into_any_element(),
            )
        }
    }

    #[gpui_kit::test]
    fn plugin_window_bounds_for_range_prefers_focused_textbox_over_fallback(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        let input_focused = Arc::new(AtomicBool::new(false));
        let focused_for_plugin = Arc::clone(&input_focused);
        let owner_win = cx.open_window(size(px(800.0), px(600.0)), move |window, cx| {
            let (mut wb, ..) = PawshWorkbench::new_split_for_test(window, cx);
            let plugin = StandaloneImeTestPlugin {
                input_focused: focused_for_plugin,
            };
            let pid = plugin.id();
            wb.services.ui_extensions.register(Box::new(plugin));
            let _ =
                wb.services
                    .ui_extensions
                    .activate(&pid, None, &std::env::temp_dir(), window, cx);
            wb
        });
        let owner_weak = owner_win.update(cx, |_, _, cx| cx.weak_entity()).unwrap();

        let plugin_win = cx.open_window(size(px(720.0), px(520.0)), move |window, cx| {
            PluginWindowView::new(
                owner_weak,
                PluginId::from("pawsh.test.standalone_ime"),
                "main".to_string(),
                "Standalone Test".to_string(),
                None,
                window,
                cx,
            )
        });
        cx.run_until_parked();
        cx.update_window(plugin_win.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();

        let elem_bounds = Bounds::new(point(px(0.0), px(0.0)), size(px(720.0), px(520.0)));
        let fallback = fallback_ime_bounds(elem_bounds);

        // 1. Without any focused textbox, standalone plugin window returns fallback bounds.
        plugin_win
            .update(cx, |view, window, cx| {
                assert_eq!(
                    view.bounds_for_range(0..0, elem_bounds, window, cx),
                    Some(fallback)
                );
            })
            .unwrap();

        // 2. When the plugin view's TextInput is focused and painted, PluginWindowView::bounds_for_range
        //    returns its real window-space caret bounds (at pl=140, pt=180+titlebar), NEVER fallback.
        input_focused.store(true, Ordering::Release);
        plugin_win
            .update(cx, |_, _, cx| {
                cx.notify();
            })
            .unwrap();
        cx.run_until_parked();
        cx.update_window(plugin_win.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();

        plugin_win
            .update(cx, |view, window, cx| {
                let rect = view
                    .bounds_for_range(0..0, elem_bounds, window, cx)
                    .expect("focused standalone textbox IME rect");
                assert_ne!(rect, fallback);
                assert!(
                    f32::from(rect.origin.x) >= 140.0,
                    "expected caret X >= 140 inside standalone plugin textbox, got {:?}",
                    rect.origin.x
                );
                assert!(
                    f32::from(rect.origin.y) >= 180.0,
                    "expected caret Y >= 180 inside standalone plugin textbox, got {:?}",
                    rect.origin.y
                );
            })
            .unwrap();
    }
}
