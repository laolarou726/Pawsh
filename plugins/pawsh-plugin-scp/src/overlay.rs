//! Per-pane GPUI 0.3 overlay for `pawsh.scp`:
//! - Translucent drag-over drop zone highlighting target SSH `user@host` and remote destination dir
//!   with zero-reflow enter/exit choreography
//! - Floating bottom-right live transfer progress toasts built on `pawsh_ui::components::{Toast,
//!   Card, ProgressBar, Button, Badge}` with smooth enter/exit motion and policy-aware damped bars

use crate::PLUGIN_ID;
use crate::state::{
    DropHoverState, ScpSharedState, ScpTransferId, ScpTransferRecord, ScpTransferStatus, ScpUiMsg,
    format_bytes, format_rate,
};
use gpui::{
    AnyElement, App, Bounds, Element, ElementId, FontWeight, GlobalElementId, InspectorElementId,
    InteractiveElement, IntoElement, LayoutId, MouseButton, ParentElement, Pixels, SharedString,
    Styled, Window, div, point, px,
};
use parking_lot::Mutex;
use pawsh_core::PaneId;
use pawsh_plugin_api::HostAction;
use pawsh_ui::components::{
    Badge, Button, ButtonVariant, Card, ControlSize, Elevation, Icon, ProgressBar, Toast, Tone,
};
use pawsh_ui::motion::{
    MotionExt, MotionPolicy, MotionTokens, PrepaintMotionElement, PresenceController,
    PresencePhase, TransitionPreset,
};
use pawsh_ui::{HostActionSink, IconName, PaneOverlayContext, ResolvedTheme, WorkspaceRenderView};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

/// Effective frame [`MotionPolicy`] respecting `view.reduce_motion`.
#[inline]
pub(crate) fn effective_motion(view: &WorkspaceRenderView<'_>) -> MotionPolicy {
    view.effective_motion()
}

fn dispatch(sink: &HostActionSink, msg: ScpUiMsg) -> impl Fn(&mut Window, &mut App) + 'static {
    let sink = Rc::clone(sink);
    move |window, cx| {
        sink(
            HostAction::plugin_message(PLUGIN_ID, msg.clone()),
            window,
            cx,
        );
    }
}

#[derive(Debug)]
struct DropZonePresenceEntry {
    last_hover: DropHoverState,
    presence: PresenceController,
}

#[derive(Debug)]
struct ToastPresenceEntry {
    record: ScpTransferRecord,
    presence: PresenceController,
}

/// Stateful per-pane presence registry enabling smooth enter AND exit animations for SFTP drop
/// zones and floating transfer toasts across `Ultra`, `Balanced`, `LowEnd`, `Minimal`, and `Off`.
#[derive(Debug, Default)]
pub struct ScpOverlayMotion {
    drop_zones: HashMap<PaneId, DropZonePresenceEntry>,
    toasts: HashMap<(PaneId, ScpTransferId), ToastPresenceEntry>,
}

impl ScpOverlayMotion {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn clear(&mut self) {
        self.drop_zones.clear();
        self.toasts.clear();
    }

    #[cfg(test)]
    pub(crate) fn tracked_drop_zone_count(&self) -> usize {
        self.drop_zones.len()
    }

    #[cfg(test)]
    pub(crate) fn tracked_toast_count(&self) -> usize {
        self.toasts.len()
    }
}

struct DropZonePresenceElement {
    id: ElementId,
    motion_state: Arc<Mutex<ScpOverlayMotion>>,
    pane_id: PaneId,
    target_open: bool,
    motion: MotionPolicy,
    render_fn: Option<Box<dyn FnOnce(PresencePhase, f32) -> AnyElement>>,
}

impl Element for DropZonePresenceElement {
    type RequestLayoutState = AnyElement;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _global_id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let now = cx.background_executor().now();
        let (phase, progress) = {
            let mut state = self.motion_state.lock();
            if let Some(entry) = state.drop_zones.get_mut(&self.pane_id) {
                entry.presence.sync_overlay_policy(&self.motion);
                entry.presence.set_open_at(self.target_open, now);
                let _ = entry.presence.tick_with_cx(window, cx, &self.motion, true);
                let phase = entry.presence.phase();
                let progress = entry.presence.clamped_value();
                if !self.target_open && !entry.presence.is_visible() {
                    state.drop_zones.remove(&self.pane_id);
                }
                (phase, progress)
            } else {
                (PresencePhase::Hidden, 0.0)
            }
        };

        let render_fn = self
            .render_fn
            .take()
            .expect("DropZonePresenceElement::request_layout called once");
        let mut el = if phase == PresencePhase::Hidden {
            div().into_any_element()
        } else {
            render_fn(phase, progress)
        };
        let layout_id = el.request_layout(window, cx);
        (layout_id, el)
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        element: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        element.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        element: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        element.paint(window, cx);
    }
}

struct ToastPresenceElement {
    id: ElementId,
    motion_state: Arc<Mutex<ScpOverlayMotion>>,
    key: (PaneId, ScpTransferId),
    target_open: bool,
    motion: MotionPolicy,
    render_fn: Option<Box<dyn FnOnce(PresencePhase, f32) -> AnyElement>>,
}

impl Element for ToastPresenceElement {
    type RequestLayoutState = AnyElement;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _global_id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let now = cx.background_executor().now();
        let (phase, progress) = {
            let mut state = self.motion_state.lock();
            if let Some(entry) = state.toasts.get_mut(&self.key) {
                entry.presence.sync_overlay_policy(&self.motion);
                entry.presence.set_open_at(self.target_open, now);
                let _ = entry.presence.tick_with_cx(window, cx, &self.motion, true);
                let phase = entry.presence.phase();
                let progress = entry.presence.clamped_value();
                if !self.target_open && !entry.presence.is_visible() {
                    state.toasts.remove(&self.key);
                }
                (phase, progress)
            } else {
                (PresencePhase::Hidden, 0.0)
            }
        };

        let render_fn = self
            .render_fn
            .take()
            .expect("ToastPresenceElement::request_layout called once");
        let mut el = if phase == PresencePhase::Hidden {
            div().into_any_element()
        } else {
            render_fn(phase, progress)
        };
        let layout_id = el.request_layout(window, cx);
        (layout_id, el)
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        element: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        element.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        element: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        element.paint(window, cx);
    }
}

fn resolve_hover(shared: &ScpSharedState, ctx: &PaneOverlayContext<'_>) -> Option<DropHoverState> {
    shared.hover_for_pane(ctx.pane_id).or_else(|| {
        if ctx.is_file_drag_over
            && let Some(live) = shared.session_registry().get(ctx.session_id)
            && live.is_connected()
        {
            Some(DropHoverState {
                pane_id: ctx.pane_id,
                session_id: ctx.session_id,
                host_label: live.profile().display_address(),
                target_dir: shared.resolve_display_target_dir(ctx.session_id),
                file_count: 0,
            })
        } else {
            None
        }
    })
}

/// Renders the SFTP drop-zone overlay and/or live transfer progress toasts for `ctx.pane_id`
/// using stateless enter presets (preserved public helper for direct callers).
pub fn render_scp_overlay(
    shared: &ScpSharedState,
    ctx: &PaneOverlayContext<'_>,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> Vec<AnyElement> {
    if !shared.is_active() || !shared.config().enabled {
        return Vec::new();
    }

    let hover = resolve_hover(shared, ctx);
    let toasts = shared.visible_toasts_for_pane(ctx.pane_id);
    if hover.is_none() && toasts.is_empty() {
        return Vec::new();
    }

    let theme = view.theme.as_ref();
    let motion = effective_motion(view);
    let mut elements = Vec::with_capacity(2);

    if let Some(h) = hover {
        let headline = format_drop_headline(&h, view);
        let host_line = view.t_args("scp.overlay.target_host", &[("host", &h.host_label)]);
        let dir_line = view.t_args("scp.overlay.target_dir", &[("dir", &h.target_dir)]);
        elements.push(render_drop_zone_view(
            ctx.pane_id.as_u64(),
            headline,
            host_line,
            dir_line,
            None,
            theme,
            motion,
        ));
    }

    if !toasts.is_empty() {
        let pane_w = f32::from(ctx.pane_bounds.size.width);
        let pane_h = f32::from(ctx.pane_bounds.size.height);
        let items: Vec<AnyElement> = toasts
            .iter()
            .map(|rec| {
                let copy = build_toast_copy(rec, view);
                render_single_toast(rec, copy, None, theme, motion, sink)
            })
            .collect();
        elements.push(render_toast_stack_container(
            ctx.pane_id.as_u64(),
            pane_w,
            pane_h,
            true,
            items,
        ));
    }

    elements
}

/// Renders the SFTP drop-zone overlay and/or live transfer progress toasts with stateful enter
/// AND exit choreography managed by [`ScpOverlayMotion`].
pub fn render_scp_overlay_with_motion(
    shared: &ScpSharedState,
    motion_state: &Arc<Mutex<ScpOverlayMotion>>,
    ctx: &PaneOverlayContext<'_>,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> Vec<AnyElement> {
    if !shared.is_active() || !shared.config().enabled {
        let mut guard = motion_state.lock();
        guard.drop_zones.remove(&ctx.pane_id);
        guard.toasts.retain(|(pane, _), _| *pane != ctx.pane_id);
        return Vec::new();
    }

    let motion = effective_motion(view);
    let hover = resolve_hover(shared, ctx);
    let live_toasts = shared.visible_toasts_for_pane(ctx.pane_id);

    let (drop_zone_item, toast_items) = {
        let mut guard = motion_state.lock();

        // Sync drop-zone presence slot for this pane
        let drop_zone_item = if let Some(h) = hover {
            guard
                .drop_zones
                .entry(ctx.pane_id)
                .and_modify(|e| e.last_hover = h.clone())
                .or_insert_with(|| DropZonePresenceEntry {
                    last_hover: h.clone(),
                    presence: PresenceController::for_overlay(false, &motion),
                });
            Some((h, true))
        } else if let Some(entry) = guard.drop_zones.get(&ctx.pane_id) {
            if entry.presence.is_visible() {
                Some((entry.last_hover.clone(), false))
            } else {
                guard.drop_zones.remove(&ctx.pane_id);
                None
            }
        } else {
            None
        };

        // Sync toast presence entries for this pane
        let mut live_ids = HashSet::with_capacity(live_toasts.len());
        let mut ordered: Vec<(ScpTransferRecord, bool)> = Vec::with_capacity(live_toasts.len());
        for rec in &live_toasts {
            live_ids.insert(rec.id);
            guard
                .toasts
                .entry((ctx.pane_id, rec.id))
                .and_modify(|e| e.record = rec.clone())
                .or_insert_with(|| ToastPresenceEntry {
                    record: rec.clone(),
                    presence: PresenceController::for_overlay(false, &motion),
                });
            ordered.push((rec.clone(), true));
        }

        let mut stale_keys = Vec::new();
        for (&(pane_id, tid), entry) in &guard.toasts {
            if pane_id != ctx.pane_id || live_ids.contains(&tid) {
                continue;
            }
            if entry.presence.is_visible() {
                ordered.push((entry.record.clone(), false));
            } else {
                stale_keys.push((pane_id, tid));
            }
        }
        for key in stale_keys {
            guard.toasts.remove(&key);
        }

        (drop_zone_item, ordered)
    };

    if drop_zone_item.is_none() && toast_items.is_empty() {
        return Vec::new();
    }

    let mut elements = Vec::with_capacity(2);

    if let Some((hover_state, target_open)) = drop_zone_item {
        let pane_u64 = ctx.pane_id.as_u64();
        let headline = format_drop_headline(&hover_state, view);
        let host_line = view.t_args(
            "scp.overlay.target_host",
            &[("host", &hover_state.host_label)],
        );
        let dir_line = view.t_args(
            "scp.overlay.target_dir",
            &[("dir", &hover_state.target_dir)],
        );
        let theme_arc = Arc::clone(view.theme);

        elements.push(
            DropZonePresenceElement {
                id: ElementId::from(("scp-drop-presence", pane_u64)),
                motion_state: Arc::clone(motion_state),
                pane_id: ctx.pane_id,
                target_open,
                motion,
                render_fn: Some(Box::new(move |phase, progress| {
                    render_drop_zone_view(
                        pane_u64,
                        headline,
                        host_line,
                        dir_line,
                        Some((phase, progress)),
                        theme_arc.as_ref(),
                        motion,
                    )
                })),
            }
            .into_any_element(),
        );
    }

    if !toast_items.is_empty() {
        let pane_w = f32::from(ctx.pane_bounds.size.width);
        let pane_h = f32::from(ctx.pane_bounds.size.height);
        let any_interactive = toast_items.iter().any(|(_, open)| *open);
        let children: Vec<AnyElement> = toast_items
            .into_iter()
            .map(|(rec, target_open)| {
                let copy = build_toast_copy(&rec, view);
                let theme_arc = Arc::clone(view.theme);
                let sink_clone = Rc::clone(sink);
                let tid = rec.id;
                ToastPresenceElement {
                    id: ElementId::from(("scp-toast-presence", tid.0)),
                    motion_state: Arc::clone(motion_state),
                    key: (ctx.pane_id, tid),
                    target_open,
                    motion,
                    render_fn: Some(Box::new(move |phase, progress| {
                        render_single_toast(
                            &rec,
                            copy,
                            Some((phase, progress)),
                            theme_arc.as_ref(),
                            motion,
                            &sink_clone,
                        )
                    })),
                }
                .into_any_element()
            })
            .collect();
        elements.push(render_toast_stack_container(
            ctx.pane_id.as_u64(),
            pane_w,
            pane_h,
            any_interactive,
            children,
        ));
    }

    elements
}

fn format_drop_headline(hover: &DropHoverState, view: &WorkspaceRenderView<'_>) -> String {
    if hover.file_count > 0 {
        view.t_args(
            "scp.overlay.drop_title",
            &[("count", &hover.file_count.to_string())],
        )
    } else {
        view.t("scp.overlay.drop_single").into_owned()
    }
}

fn render_drop_zone_view(
    pane_id_u64: u64,
    headline: String,
    host_line: String,
    dir_line: String,
    presence: Option<(PresencePhase, f32)>,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
) -> AnyElement {
    let ct = &theme.components;
    let base_scrim = ct.bg.alpha(if ct.is_light { 0.72 } else { 0.74 });

    let card = Card::new(ct)
        .elevation(Elevation::Popover)
        .padding(18.0)
        .radius(ct.radius_lg)
        .motion(motion)
        .child(
            div()
                .w_full()
                .overflow_hidden()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .w(px(38.0))
                        .h(px(38.0))
                        .flex_shrink_0()
                        .rounded_full()
                        .bg(ct.accent_subtle)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(Icon::new(IconName::ArrowUp, 18.0, ct.accent)),
                )
                .child(
                    div()
                        .min_w_0()
                        .max_w_full()
                        .text_size(px(13.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(ct.text)
                        .truncate()
                        .child(SharedString::from(headline)),
                )
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_center()
                        .gap(px(6.0))
                        .child(
                            Badge::new(host_line, ct)
                                .tone(Tone::Neutral)
                                .size(ControlSize::Sm)
                                .icon(IconName::Server)
                                .max_width(316.0),
                        )
                        .child(
                            Badge::new(dir_line, ct)
                                .tone(Tone::Accent)
                                .size(ControlSize::Sm)
                                .icon(IconName::Folder)
                                .monospace(true)
                                .max_width(316.0),
                        ),
                ),
        );

    let card_shell = div().w_full().max_w(px(360.0)).min_w_0().child(card);

    let (scrim_alpha, card_el): (f32, AnyElement) = if let Some((_phase, progress)) = presence {
        let p = progress.clamp(0.0, 1.0);
        let dy = if motion.should_animate_overlay() && motion.page_slide_motion {
            MotionTokens::DEFAULT.slide_sm * (1.0 - p)
        } else {
            0.0
        };
        let el = PrepaintMotionElement::new(card_shell.opacity(p), point(px(0.0), px(dy)), false)
            .into_any_element();
        (p, el)
    } else {
        let el = card_shell.motion_enter(
            ("scp-drop-card-enter", pane_id_u64),
            &motion,
            TransitionPreset::ModalEnter,
        );
        (1.0, el)
    };

    let overlay = div()
        .absolute()
        .inset(px(8.0))
        .rounded(px(10.0))
        .bg(base_scrim.alpha(base_scrim.a * scrim_alpha))
        .border_2()
        .border_color(ct.accent.alpha(scrim_alpha))
        .overflow_hidden()
        .p(px(12.0))
        .flex()
        .items_center()
        .justify_center()
        .child(card_el);

    if presence.is_some() {
        overlay.into_any_element()
    } else {
        overlay.motion_enter(
            ("scp-drop-scrim-enter", pane_id_u64),
            &motion,
            TransitionPreset::Fade,
        )
    }
}

fn render_toast_stack_container(
    pane_id_u64: u64,
    pane_width_px: f32,
    pane_height_px: f32,
    interactive: bool,
    items: Vec<AnyElement>,
) -> AnyElement {
    let stack_width = if pane_width_px.is_finite() && pane_width_px > 40.0 {
        (pane_width_px - 28.0).clamp(220.0, 320.0)
    } else {
        310.0
    };
    let max_stack_h = if pane_height_px.is_finite() && pane_height_px > 80.0 {
        (pane_height_px - 48.0).max(96.0)
    } else {
        320.0
    };
    let mut stack = div()
        .id(("scp-toast-stack", pane_id_u64))
        .absolute()
        .right(px(16.0))
        .bottom(px(36.0))
        .w(px(stack_width))
        .max_h(px(max_stack_h))
        .overflow_hidden()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .children(items);

    if interactive {
        stack = stack
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation());
    }
    stack.into_any_element()
}

struct ToastCopy {
    tone: Tone,
    icon: IconName,
    title: String,
    subtitle: String,
    cancel_label: String,
    dismiss_label: String,
}

fn build_toast_copy(rec: &ScpTransferRecord, view: &WorkspaceRenderView<'_>) -> ToastCopy {
    let cancel_label = view.t("scp.toast.cancel").into_owned();
    let dismiss_label = view.t("scp.toast.dismiss").into_owned();
    let (tone, icon, title, subtitle) = match &rec.status {
        ScpTransferStatus::Running => {
            let title = view.t_args(
                "scp.toast.uploading",
                &[
                    ("done", &rec.items_completed.to_string()),
                    ("total", &rec.items_total.to_string()),
                ],
            );
            let sub = format!(
                "{} · {} / {} · {}",
                rec.current_item,
                format_bytes(rec.bytes_transferred),
                format_bytes(rec.total_bytes),
                format_rate(rec.speed_bytes_per_sec)
            );
            (Tone::Accent, IconName::ArrowUp, title, sub)
        }
        ScpTransferStatus::Completed {
            files_transferred,
            directories_created,
        } => {
            let (key, count) = if *files_transferred == 0 && *directories_created > 0 {
                ("scp.toast.completed_dirs", *directories_created)
            } else {
                ("scp.toast.completed", rec.items_completed)
            };
            let title = view.t_args(key, &[("count", &count.to_string())]);
            let sub = format!(
                "{} → {} ({})",
                rec.host_label,
                rec.target_dir,
                format_bytes(rec.bytes_transferred)
            );
            (Tone::Success, IconName::Check, title, sub)
        }
        ScpTransferStatus::Cancelled => (
            Tone::Warning,
            IconName::Close,
            view.t("scp.toast.cancelled").into_owned(),
            format!("{} → {}", rec.current_item, rec.target_dir),
        ),
        ScpTransferStatus::Failed(err) => (
            Tone::Danger,
            IconName::ShieldAlert,
            view.t_args("scp.toast.failed", &[("error", err)]),
            format!("{} → {}", rec.host_label, rec.target_dir),
        ),
    };

    ToastCopy {
        tone,
        icon,
        title,
        subtitle,
        cancel_label,
        dismiss_label,
    }
}

fn render_single_toast(
    rec: &ScpTransferRecord,
    copy: ToastCopy,
    presence: Option<(PresencePhase, f32)>,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &theme.components;
    let exiting = matches!(presence, Some((PresencePhase::Exiting, _)));

    if !rec.status.is_running() {
        let dismiss_cb = dispatch(sink, ScpUiMsg::DismissToast(rec.id));
        let mut toast = Toast::new(("scp-toast", rec.id.0), copy.subtitle, ct)
            .title(copy.title)
            .tone(copy.tone)
            .full_width(true)
            .icon(copy.icon)
            .close_icon(IconName::Close)
            .dismiss_tooltip(copy.dismiss_label)
            .motion(motion)
            .on_dismiss(move |window, cx| {
                if !exiting {
                    dismiss_cb(window, cx);
                }
            });
        if let Some((phase, progress)) = presence {
            toast = toast.presence(phase, progress);
        }
        return div()
            .id(("scp-toast-item", rec.id.0))
            .w_full()
            .child(toast)
            .into_any_element();
    }

    let frac = rec.fraction();
    let cancel_cb = dispatch(sink, ScpUiMsg::CancelTransfer(rec.id));
    let cancel_btn = Button::new(("scp-toast-cancel", rec.id.0), copy.cancel_label, ct)
        .variant(ButtonVariant::Secondary)
        .size(ControlSize::Xs)
        .disabled(exiting)
        .motion(motion)
        .on_click(move |window, cx| {
            if !exiting {
                cancel_cb(window, cx);
            }
        });

    let running_card = div().id(("scp-toast-item", rec.id.0)).w_full().child(
        Card::new(ct)
            .elevation(Elevation::Popover)
            .padding(11.0)
            .radius(ct.radius_md)
            .motion(motion)
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .min_w_0()
                                    .flex_1()
                                    .child(Icon::new(copy.icon, 14.0, ct.accent))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_size(px(11.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(ct.text)
                                            .truncate()
                                            .child(SharedString::from(copy.title)),
                                    ),
                            )
                            .child(div().flex_shrink_0().child(cancel_btn)),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .text_size(px(10.5))
                            .text_color(ct.text_muted)
                            .truncate()
                            .child(SharedString::from(copy.subtitle)),
                    )
                    .child(
                        ProgressBar::new(("scp-toast-progress", rec.id.0), frac, ct)
                            .height(4.0)
                            .tone(Tone::Accent)
                            .motion(motion),
                    ),
            ),
    );

    if let Some((_phase, progress)) = presence {
        let p = progress.clamp(0.0, 1.0);
        let dy = if motion.should_animate_overlay() && motion.page_slide_motion {
            MotionTokens::DEFAULT.slide_md * (1.0 - p)
        } else {
            0.0
        };
        PrepaintMotionElement::new(running_card.opacity(p), point(px(0.0), px(dy)), false)
            .into_any_element()
    } else {
        running_card.motion_enter(
            ("scp-toast-enter", rec.id.0),
            &motion,
            TransitionPreset::ToastEnter,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlay_motion_clear_resets_tracked_entries_and_respects_policy() {
        let mut motion = ScpOverlayMotion::new();
        assert_eq!(motion.tracked_drop_zone_count(), 0);
        assert_eq!(motion.tracked_toast_count(), 0);

        let instant = MotionPolicy::instant();
        let mut ctrl = PresenceController::for_overlay(false, &instant);
        ctrl.set_open(true);
        assert!(ctrl.is_visible());
        assert!(!ctrl.is_animating());
        assert_eq!(ctrl.phase(), PresencePhase::Entered);
        ctrl.set_open(false);
        assert!(!ctrl.is_visible());
        assert_eq!(ctrl.phase(), PresencePhase::Hidden);

        let low_end = MotionPolicy::low_end();
        assert!(low_end.should_animate_overlay());
        assert!(!low_end.page_slide_motion);

        motion.clear();
        assert_eq!(motion.tracked_drop_zone_count(), 0);
        assert_eq!(motion.tracked_toast_count(), 0);
    }
}
