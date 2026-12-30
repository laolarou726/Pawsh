//! Right-click terminal context menu state, scale-aware viewport clamping via
//! [`pawsh_ui::ViewportScaleMetrics`], acrylic backdrop surface, and dismissal logic.

use super::TerminalPaneView;
use super::a11y_sync::PaneA11yEvent;
use super::hyperlinks::{format_link_target, open_link_target};
use crate::i18n::WorkbenchKey;
use gpui_kit::{
    ClipboardItem, Context, FontWeight, InteractiveElement, IntoElement, MouseButton,
    ParentElement, Pixels, Point, SharedString, Size, StatefulInteractiveElement, Styled, Window,
    div, point, px, size,
};
use pawsh_core::{KeyCode, Modifiers as TermModifiers, global_i18n};
use pawsh_motion::{
    MotionTokens, PopoverEdge, PrepaintMotionElement, PresencePhase, SmoothScrollExt, lerp_hsla,
    with_hover_motion_cx,
};
use pawsh_plugin_api::{CommandId, HostAction};
use pawsh_term::DetectedLink;
use pawsh_ui::{
    AcrylicBackdrop, AcrylicSurfaceKind, I18nUiExt, IconName, ResolvedTheme, UiScale,
    ViewportScaleMetrics, WhenExt, render_icon, ui_rem,
};

/// Snapshot of an open or exiting terminal right-click context menu.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct PaneContextMenuState {
    pub(super) open_seq: u64,
    pub(super) local_pos: Point<Pixels>,
    pub(super) link: Option<DetectedLink>,
}

/// Computes scale-aware `(menu_w, menu_h)` in logical pixels for the terminal context menu
/// using [`ViewportScaleMetrics`] clamped cleanly inside `pane_size`.
#[inline]
#[must_use]
pub(super) fn context_menu_dimensions(
    pane_size: Size<Pixels>,
    scale: UiScale,
    search_available: bool,
    has_link: bool,
) -> (f32, f32) {
    let pane_w = f32::from(pane_size.width).max(220.0);
    let pane_h = f32::from(pane_size.height).max(200.0);
    let pane_metrics = ViewportScaleMetrics::new(size(px(pane_w), px(pane_h)), scale);
    let menu_w = f32::from(pane_metrics.clamp_width_px(264.0, 180.0, 264.0, 12.0));
    let base_h = if search_available {
        232.0_f32
    } else {
        204.0_f32
    };
    let natural_menu_h =
        pane_metrics
            .scale
            .to_px_f32(if has_link { base_h + 54.0_f32 } else { base_h });
    let max_menu_h = (pane_h - 12.0).max(80.0);
    let menu_h = natural_menu_h.min(max_menu_h);
    (menu_w, menu_h)
}

/// Determines whether the context menu unfolds downward from the cursor (`Top`) or upward
/// when clamped against the bottom edge of the pane (`Bottom`).
#[inline]
pub(super) fn context_menu_anchor_edge(local_y: f32, clamped_y: f32, menu_h: f32) -> PopoverEdge {
    if local_y > clamped_y + menu_h * 0.5 {
        PopoverEdge::Bottom
    } else {
        PopoverEdge::Top
    }
}

/// Returns `true` when an open pane context menu needs the workbench's downsampled
/// [`pawsh_ui::WindowBackdropBlurMap`] refreshed for live acrylic blur behind the menu.
#[inline]
#[must_use]
pub(super) const fn should_sync_context_menu_backdrop_blur(
    context_menu_open: bool,
    acrylic_blur: bool,
) -> bool {
    context_menu_open && acrylic_blur
}

impl TerminalPaneView {
    #[inline]
    pub fn has_context_menu(&self) -> bool {
        self.pane_context_menu.target().is_some()
    }

    #[inline]
    pub fn has_visible_context_menu(&self) -> bool {
        self.pane_context_menu.is_visible()
    }

    /// Configures whether the parent workbench hosts and paints the pane context menu above
    /// per-pane overlays (command blocks, search, intellisense) and custom scrollbars (minimap).
    #[inline]
    pub fn set_host_renders_context_menu(&mut self, hosted: bool) {
        self.host_renders_context_menu = hosted;
    }

    /// Ticks and renders the right-click context menu for host-level mounting above pane
    /// overlays and custom scrollbars (minimap).
    pub fn render_hosted_context_menu(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui_kit::AnyElement> {
        self.pane_context_menu.rendered()?;
        let progress = self
            .pane_context_menu
            .tick_with_cx(window, cx, &self.motion)
            .clamp(0.0, 1.0);
        let menu = self.pane_context_menu.rendered().cloned()?;
        let phase = self.pane_context_menu.phase();
        Some(self.render_context_menu(&menu, phase, progress, window, cx))
    }

    pub(super) fn open_context_menu(
        &mut self,
        local_pos: Point<Pixels>,
        link: Option<DetectedLink>,
        cx: &mut Context<Self>,
    ) {
        self.pane_context_menu_seq = self.pane_context_menu_seq.wrapping_add(1);
        let next = PaneContextMenuState {
            open_seq: self.pane_context_menu_seq,
            local_pos,
            link,
        };
        let now = cx.background_executor().now();
        self.pane_context_menu
            .set_target(Some(next), now, &self.motion);
        if (self.host_renders_context_menu
            || should_sync_context_menu_backdrop_blur(true, self.theme.components.acrylic_blur))
            && let Some(cb) = &self.on_overlay_sync
        {
            cb(cx);
        }
        cx.notify();
    }

    pub(super) fn close_context_menu(&mut self, cx: &mut Context<Self>) -> bool {
        if self.pane_context_menu.target().is_none() {
            return false;
        }
        let now = cx.background_executor().now();
        self.pane_context_menu.set_target(None, now, &self.motion);
        if self.host_renders_context_menu
            && let Some(cb) = &self.on_overlay_sync
        {
            cb(cx);
        }
        cx.notify();
        true
    }

    /// Dismisses the active inline pane overlay (context menu -> paste confirmation ->
    /// OSC 52 clipboard read banner -> Quick Select Hints -> Vi / Copy Mode `Escape`).
    pub fn dismiss_context_menu(&mut self, cx: &mut Context<Self>) -> bool {
        if self.close_context_menu(cx) {
            return true;
        }
        if self.cancel_pending_paste(cx) {
            return true;
        }
        if self.deny_pending_clipboard_load(cx) {
            return true;
        }
        if self.hint_session.take().is_some() {
            self.last_a11y_sync_fp = 0;
            self.emit_a11y_event(PaneA11yEvent::ModeTransition, cx);
            cx.notify();
            return true;
        }
        if self.is_vi_mode() {
            self.dispatch_vi_key(KeyCode::Escape, TermModifiers::empty(), cx);
            return true;
        }
        false
    }

    pub(super) fn render_context_menu(
        &self,
        menu: &PaneContextMenuState,
        phase: PresencePhase,
        progress: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let theme = self.theme.as_ref();
        let i18n = global_i18n().snapshot();
        let bounds = self.bounds_cell.get();
        let pane_w = f32::from(bounds.size.width).max(220.0);
        let pane_h = f32::from(bounds.size.height).max(200.0);
        let window_metrics = ViewportScaleMetrics::from_window(window);
        let (menu_w, menu_h) = context_menu_dimensions(
            bounds.size,
            window_metrics.scale,
            self.search_available,
            menu.link.is_some(),
        );

        let x = f32::from(menu.local_pos.x).clamp(6.0, (pane_w - menu_w - 6.0).max(6.0));
        let y = f32::from(menu.local_pos.y).clamp(6.0, (pane_h - menu_h - 6.0).max(6.0));
        let interactive = !phase.is_exiting();

        let has_sel = self.has_selection();
        let (copy_hint, paste_hint, find_hint, vi_hint, hints_hint) = if cfg!(target_os = "macos") {
            ("⌘C", "⌘V", "⌘F", "⌘⇧Space", "⌘⇧O")
        } else {
            (
                "Ctrl+Shift+C",
                "Ctrl+Shift+V",
                "Ctrl+Shift+F",
                "Ctrl+Shift+Space",
                "Ctrl+Shift+O",
            )
        };

        let copy_row = context_menu_item(
            ("pane-ctx-copy", self.pane_id.as_u64()),
            IconName::Copy,
            i18n.msg_shared(WorkbenchKey::ContextMenuCopy),
            Some(copy_hint),
            has_sel,
            interactive,
            theme,
            cx.listener(|this, _, _, cx| {
                let _ = this.close_context_menu(cx);
                if let Some(text) = this.copy_selection_and_clear(cx) {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                }
                cx.notify();
            }),
        );

        let paste_row = context_menu_item(
            ("pane-ctx-paste", self.pane_id.as_u64()),
            IconName::ClipboardPaste,
            i18n.msg_shared(WorkbenchKey::ContextMenuPaste),
            Some(paste_hint),
            true,
            interactive,
            theme,
            cx.listener(|this, _, _, cx| {
                let _ = this.close_context_menu(cx);
                if let Some(item) = cx.read_from_clipboard()
                    && let Some(text) = item.text()
                    && !text.is_empty()
                {
                    this.paste_text(text, cx);
                }
                cx.notify();
            }),
        );

        let select_all_row = context_menu_item(
            ("pane-ctx-select-all", self.pane_id.as_u64()),
            IconName::CheckSquare,
            i18n.msg_shared(WorkbenchKey::ContextMenuSelectAll),
            None,
            true,
            interactive,
            theme,
            cx.listener(|this, _, _, cx| {
                let _ = this.close_context_menu(cx);
                this.select_all(cx);
            }),
        );

        let find_row = self.search_available.then(|| {
            context_menu_item(
                ("pane-ctx-find", self.pane_id.as_u64()),
                IconName::Search,
                i18n.msg_shared(WorkbenchKey::ContextMenuFind),
                Some(find_hint),
                true,
                interactive,
                theme,
                cx.listener(|this, _, window, cx| {
                    let _ = this.close_context_menu(cx);
                    (this.action_sink)(
                        HostAction::InvokeCommand(CommandId::new("search.open")),
                        window,
                        cx,
                    );
                    cx.notify();
                }),
            )
        });

        let vi_row = context_menu_item(
            ("pane-ctx-vi", self.pane_id.as_u64()),
            IconName::Keyboard,
            i18n.msg_shared(WorkbenchKey::PaneViMenuLabel),
            Some(vi_hint),
            true,
            interactive,
            theme,
            cx.listener(|this, _, _, cx| {
                let _ = this.close_context_menu(cx);
                this.toggle_vi_mode(cx);
            }),
        );

        let hints_row = context_menu_item(
            ("pane-ctx-hints", self.pane_id.as_u64()),
            IconName::MousePointerClick,
            i18n.msg_shared(WorkbenchKey::PaneHintsMenuLabel),
            Some(hints_hint),
            true,
            interactive,
            theme,
            cx.listener(|this, _, _, cx| {
                let _ = this.close_context_menu(cx);
                this.toggle_hints_mode(cx);
            }),
        );

        let clear_row = context_menu_item(
            ("pane-ctx-clear", self.pane_id.as_u64()),
            IconName::Trash,
            i18n.msg_shared(WorkbenchKey::ContextMenuClearScrollback),
            None,
            true,
            interactive,
            theme,
            cx.listener(|this, _, _, cx| {
                let _ = this.close_context_menu(cx);
                this.clear_scrollback(cx);
            }),
        );

        let ct = &theme.components;
        let surface_max_h = (pane_h - 12.0).max(80.0);
        let items_max_h = (surface_max_h - 10.0).max(60.0);
        let surface = div()
            .id(("terminal-pane-context-menu", self.pane_id.as_u64()))
            .relative()
            .w_full()
            .max_h(px(surface_max_h))
            .p(px(4.0))
            .rounded(ui_rem(ct.radius_md))
            .overflow_hidden()
            .when(!ct.acrylic_blur, |d| d.bg(ct.popover_bg))
            .border_1()
            .border_color(ct.border_overlay)
            .shadow(ct.popover_shadow(&self.motion))
            .flex()
            .flex_col()
            .when(interactive, |d| {
                d.cursor_default()
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .on_scroll(|_, _, cx| cx.stop_propagation())
            })
            .child(
                AcrylicBackdrop::new(AcrylicSurfaceKind::FloatingPopover, ct.popover_bg, ct)
                    .radius(ct.radius_md),
            )
            .when(!ct.acrylic_blur, |d| {
                d.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .h(px(1.0))
                        .bg(ct.specular_rim),
                )
            });

        let mut items_list = div()
            .id(("terminal-pane-context-menu-items", self.pane_id.as_u64()))
            .w_full()
            .min_h(px(0.0))
            .max_h(px(items_max_h))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(1.0));

        if let Some(link) = menu.link.clone() {
            let link_open = link.clone();
            let link_copy = format_link_target(&link.target);
            let open_row = context_menu_item(
                ("pane-ctx-open-link", self.pane_id.as_u64()),
                IconName::ExternalLink,
                i18n.msg_shared(WorkbenchKey::PaneLinkOpen),
                None,
                true,
                interactive,
                theme,
                cx.listener(move |this, _, _, cx| {
                    let _ = this.close_context_menu(cx);
                    let cwd = this.active_cwd();
                    if let Err(err) = open_link_target(&link_open.target, cwd.as_deref()) {
                        let err_str = err.to_string();
                        let msg = global_i18n()
                            .snapshot()
                            .fmt_shared(WorkbenchKey::pane_link_open_failed(err_str.as_str()));
                        this.show_feedback_banner(msg, cx);
                    }
                    cx.notify();
                }),
            );
            let copy_link_row = context_menu_item(
                ("pane-ctx-copy-link", self.pane_id.as_u64()),
                IconName::Link,
                i18n.msg_shared(WorkbenchKey::PaneLinkCopy),
                None,
                true,
                interactive,
                theme,
                cx.listener(move |this, _, _, cx| {
                    let _ = this.close_context_menu(cx);
                    cx.write_to_clipboard(ClipboardItem::new_string(link_copy.clone()));
                    cx.notify();
                }),
            );
            items_list = items_list
                .child(open_row)
                .child(copy_link_row)
                .child(div().w_full().h(px(1.0)).my(px(3.0)).bg(ct.border_divider));
        }

        items_list = items_list
            .child(copy_row)
            .child(paste_row)
            .child(select_all_row)
            .child(div().w_full().h(px(1.0)).my(px(3.0)).bg(ct.border_divider))
            .when_some(find_row, ParentElement::child)
            .child(vi_row)
            .child(hints_row)
            .child(clear_row);

        let surface = surface.child(items_list.smooth_scroll());

        let p = progress.clamp(0.0, 1.0);
        let travel = if self.motion.should_animate_overlay() && self.motion.page_slide_motion {
            MotionTokens::DEFAULT.slide_sm
        } else {
            0.0
        };
        let edge = context_menu_anchor_edge(f32::from(menu.local_pos.y), y, menu_h);
        let (dx, dy) = edge.enter_offset(travel);
        let inv = 1.0 - p;
        let animated_surface = PrepaintMotionElement::new(
            surface.opacity(p),
            point(px(dx * inv), px(dy * inv)),
            false,
        );

        div()
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(menu_w))
            .child(animated_surface)
            .into_any_element()
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "context menu item builder pairs identity, visuals, enabled/interactive flags, and click handler"
)]
fn context_menu_item(
    id: (&'static str, u64),
    icon: IconName,
    label: impl Into<SharedString>,
    shortcut: Option<&'static str>,
    enabled: bool,
    interactive: bool,
    theme: &ResolvedTheme,
    on_click: impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut gpui_kit::App) + 'static,
) -> impl IntoElement {
    let label: SharedString = label.into();
    let fg = if enabled {
        theme.text
    } else {
        theme.text_muted
    };
    let icon_color = if enabled {
        theme.text_muted
    } else {
        theme.border
    };
    let hover_bg = theme.control_hover_bg;
    let text_muted = theme.text_muted;

    with_hover_motion_cx(id, enabled && interactive, move |hover_t| {
        let mut row = div()
            .id("ctx-item-body")
            .w_full()
            .px(px(8.0))
            .py(px(5.0))
            .rounded(px(5.0))
            .bg(lerp_hsla(gpui_kit::transparent_black(), hover_bg, hover_t))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.0))
            .child(
                div()
                    .flex_1()
                    .min_w(ui_rem(0.0))
                    .flex()
                    .items_center()
                    .gap(px(7.0))
                    .child(render_icon(icon, 13.0, icon_color))
                    .child(
                        div()
                            .flex_1()
                            .min_w(ui_rem(0.0))
                            .text_size(ui_rem(12.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(fg)
                            .whitespace_nowrap()
                            .truncate()
                            .child(label),
                    ),
            );

        if let Some(hint) = shortcut {
            row = row.child(
                div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .text_size(ui_rem(10.5))
                    .text_color(text_muted)
                    .child(hint),
            );
        }

        if enabled && interactive {
            row = row.cursor_pointer().on_click(on_click);
        } else if !enabled {
            row = row.opacity(0.5);
        }
        row
    })
}
