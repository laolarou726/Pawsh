//! Titlebar trigger, bottom multi-window Broadcast Bar, and per-pane `"BROADCAST"` overlay pill
//! built on `pawsh_ui::components::*` and `pawsh_ui::motion::*`.

use crate::i18n::BroadcastKey;
use crate::state::{BroadcastMessage, BroadcastState, collect_targets, is_prod_env_tag};
use crate::{ACTIONS, CMD_TOGGLE_BROADCAST};
use gpui_kit::{
    AnyElement, App, Bounds, Element, ElementId, FontWeight, GlobalElementId, InspectorElementId,
    InteractiveElement, IntoElement, LayoutId, MouseButton, ParentElement, Pixels,
    StatefulInteractiveElement, Styled, Window, div, point, px,
};
use parking_lot::Mutex;
use pawsh_core::{CoreKey, SessionId, WindowId};
use pawsh_plugin_api::{BroadcastTargetInfo, HostAction};
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, ComponentTheme, ControlSize, Divider, Icon, IconButton,
    StatusDot, TextInput, Tone,
};
use pawsh_ui::motion::{
    MotionChannel, MotionExt, MotionPolicy, MotionTokens, PrepaintMotionElement,
    PresenceController, PresencePhase, SmoothScrollExt, SpringPreset, TransitionPreset, lerp_hsla,
    with_hover_motion, with_motion_value,
};
use pawsh_ui::ui_rem;
use pawsh_ui::{
    AcrylicBackdrop, AcrylicSurfaceKind, HostActionSink, ICON_TOOLBAR, IconName,
    PaneOverlayContext, WorkspaceRenderView, rgb_to_hsla,
};
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;

const BAR_SLIDE_TRAVEL_PX: f32 = 14.0;

fn dispatch_msg(
    sink: &HostActionSink,
    msg: BroadcastMessage,
) -> impl Fn(&mut Window, &mut App) + 'static {
    let sink = Rc::clone(sink);
    move |window, cx| {
        sink(ACTIONS.message(msg.clone()), window, cx);
    }
}

struct BroadcastBarPresenceElement {
    id: ElementId,
    target_open: bool,
    motion: MotionPolicy,
    presence: Arc<Mutex<PresenceController>>,
    render_fn: Option<Box<dyn FnOnce(PresencePhase, f32) -> AnyElement>>,
}

impl Element for BroadcastBarPresenceElement {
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
            let mut ctrl = self.presence.lock();
            ctrl.sync_policy(&self.motion);
            ctrl.set_open_at(self.target_open, now);
            let _ = ctrl.tick_with_cx(window, cx, &self.motion, false);
            (ctrl.phase(), ctrl.clamped_value())
        };

        let render_fn = self
            .render_fn
            .take()
            .expect("BroadcastBarPresenceElement::request_layout called once");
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

/// Renders the compact titlebar quick-toggle button for Broadcast Mode (`26×26px` icon button,
/// expanding with a compact numeric count when broadcast mode is active with selected targets).
pub fn render_titlebar_toggle(
    state: &BroadcastState,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let motion = view.effective_motion();
    let active = state.broadcast_open;
    let targets = active.then(|| collect_targets(view));
    let selected_count = targets.as_ref().map_or(state.selected_sessions.len(), |t| {
        state.active_selected_ids(t).len()
    });
    let has_prod = targets
        .as_ref()
        .is_some_and(|t| state.selected_prod_count(t) > 0);
    let show_count = active && selected_count > 0;
    let tooltip = view.msg(BroadcastKey::TitlebarLabel);
    let toggle_sink = Rc::clone(sink);

    let trigger: AnyElement = if show_count {
        Button::new("titlebar-broadcast-toggle", selected_count.to_string(), ct)
            .variant(if has_prod {
                ButtonVariant::DangerOutline
            } else {
                ButtonVariant::Subtle
            })
            .size(ControlSize::Sm)
            .icon(IconName::Radio)
            .tooltip(tooltip)
            .motion(motion)
            .on_click(move |window, cx| {
                toggle_sink(HostAction::invoke_command(CMD_TOGGLE_BROADCAST), window, cx);
            })
            .into_any_element()
    } else {
        IconButton::new("titlebar-broadcast-toggle", IconName::Radio, ct)
            .variant(ButtonVariant::Ghost)
            .box_size(view.chrome_metrics().titlebar_btn_box)
            .icon_size(ICON_TOOLBAR)
            .radius(ct.radius_sm)
            .active(active)
            .tooltip(tooltip)
            .motion(motion)
            .on_click(move |window, cx| {
                toggle_sink(HostAction::invoke_command(CMD_TOGGLE_BROADCAST), window, cx);
            })
            .into_any_element()
    };

    div()
        .flex_shrink_0()
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .child(trigger)
        .into_any_element()
}

/// Renders the bottom Broadcast Bar with stateful smooth enter & exit choreography (zero-reflow
/// clipped prepaint slide+fade on `Ultra`/`Balanced`, instant 0-frame snap on `LowEnd`/`Off`).
pub fn render_broadcast_bar_with_presence(
    state: &BroadcastState,
    presence: &Arc<Mutex<PresenceController>>,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> Option<AnyElement> {
    let is_open = state.broadcast_open;
    if !is_open && !presence.lock().is_visible() {
        return None;
    }

    let motion = view.effective_motion();
    let scale = view.scale();
    let bar_div = build_broadcast_bar_div(state, view, motion, sink);

    Some(
        BroadcastBarPresenceElement {
            id: ElementId::Name("pawsh-broadcast-bar-presence".into()),
            target_open: is_open,
            motion,
            presence: Arc::clone(presence),
            render_fn: Some(Box::new(move |_phase, progress| {
                let p = progress.clamp(0.0, 1.0);
                let offset_y = if motion.should_animate_panel() && motion.page_slide_motion {
                    BAR_SLIDE_TRAVEL_PX * (1.0 - p)
                } else {
                    0.0
                };
                PrepaintMotionElement::new(
                    bar_div.opacity(p),
                    point(px(0.0), scale.to_px(offset_y)),
                    true,
                )
                .into_any_element()
            })),
        }
        .into_any_element(),
    )
}

/// Renders the dedicated bottom Broadcast Bar (`TerminalBarDock::Bottom`) with multi-window
/// target selector chips, production safety guard, and unified keyboard input box.
pub fn render_broadcast_bar(
    state: &BroadcastState,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let motion = view.effective_motion();
    build_broadcast_bar_div(state, view, motion, sink).motion_enter(
        "pawsh-broadcast-bar-enter",
        &motion,
        TransitionPreset::Slide {
            dx: 0.0,
            dy: BAR_SLIDE_TRAVEL_PX,
        },
    )
}

fn build_broadcast_bar_div(
    state: &BroadcastState,
    view: &WorkspaceRenderView<'_>,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let targets = collect_targets(view);

    let total_count = targets.len();
    let selected_ids = state.active_selected_ids(&targets);
    let selected_count = selected_ids.len();
    let prod_count = state.selected_prod_count(&targets);
    let prod_blocked = state.is_blocked_by_prod_guard(&targets);

    let distinct_windows: HashSet<WindowId> = targets.iter().map(|t| t.window_id).collect();
    let multi_window = distinct_windows.len() > 1;

    let all_ids: Vec<SessionId> = targets.iter().map(|t| t.session_id).collect();
    let window_ids: Vec<SessionId> = targets
        .iter()
        .filter(|t| t.window_id == view.window_id)
        .map(|t| t.session_id)
        .collect();
    let non_prod_ids: Vec<SessionId> = targets
        .iter()
        .filter(|t| !is_prod_env_tag(t.env_tag.as_deref()))
        .map(|t| t.session_id)
        .collect();

    let count_label = view.fmt(BroadcastKey::bar_selected_count(
        selected_count,
        total_count,
    ));

    // Header row: plain muted title + counts + quick target selection actions
    let header_accent = if prod_count > 0 { ct.danger } else { ct.accent };
    let mut header_left = div()
        .flex()
        .items_center()
        .flex_wrap()
        .min_w(px(0.0))
        .gap(px(6.0))
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(4.0))
                .text_size(ui_rem(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(header_accent)
                .child(Icon::new(IconName::Zap, 12.0, header_accent))
                .child(view.msg(BroadcastKey::BarBadge)),
        )
        .child(
            div()
                .flex_shrink_0()
                .text_size(ui_rem(11.0))
                .text_color(ct.text_muted)
                .child("·"),
        )
        .child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_size(ui_rem(11.0))
                .text_color(ct.text_muted)
                .child(count_label),
        );

    if multi_window {
        header_left = header_left
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(ui_rem(11.0))
                    .text_color(ct.text_muted)
                    .child("·"),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .text_size(ui_rem(11.0))
                    .text_color(ct.text_muted)
                    .child(view.fmt(BroadcastKey::bar_windows_count(distinct_windows.len()))),
            );
    }

    if let Some((sent_targets, sent_bytes)) = state.last_broadcast {
        header_left = header_left
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(ui_rem(11.0))
                    .text_color(ct.text_muted)
                    .child("·"),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .text_size(ui_rem(11.0))
                    .text_color(ct.success)
                    .child(view.fmt(BroadcastKey::bar_sent_summary(sent_bytes, sent_targets))),
            );
    }

    let window_all_selected = !window_ids.is_empty()
        && selected_count == window_ids.len()
        && window_ids
            .iter()
            .all(|id| state.selected_sessions.contains(id));
    let non_prod_all_selected = !non_prod_ids.is_empty()
        && selected_count == non_prod_ids.len()
        && non_prod_ids
            .iter()
            .all(|id| state.selected_sessions.contains(id));

    let quick_actions = div()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(2.0))
        .child(
            Button::new(
                "broadcast-select-all",
                view.msg(BroadcastKey::BarSelectAll),
                ct,
            )
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Xs)
            .selected(total_count > 0 && selected_count == total_count)
            .disabled(total_count == 0)
            .motion(motion)
            .on_click(dispatch_msg(sink, BroadcastMessage::SelectAll(all_ids))),
        )
        .child(
            Button::new(
                "broadcast-select-window",
                view.msg(BroadcastKey::BarSelectWindow),
                ct,
            )
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Xs)
            .selected(window_all_selected)
            .disabled(window_ids.is_empty())
            .motion(motion)
            .on_click(dispatch_msg(
                sink,
                BroadcastMessage::SelectCurrentWindow(window_ids),
            )),
        )
        .child(
            Button::new(
                "broadcast-select-non-prod",
                view.msg(BroadcastKey::BarSelectNonProd),
                ct,
            )
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Xs)
            .selected(non_prod_all_selected)
            .disabled(non_prod_ids.is_empty())
            .motion(motion)
            .on_click(dispatch_msg(
                sink,
                BroadcastMessage::SelectNonProd(non_prod_ids),
            )),
        )
        .child(
            Button::new(
                "broadcast-select-none",
                view.msg(BroadcastKey::BarSelectNone),
                ct,
            )
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Xs)
            .disabled(selected_count == 0)
            .motion(motion)
            .on_click(dispatch_msg(sink, BroadcastMessage::ClearTargets)),
        )
        .child(
            div()
                .h(ui_rem(14.0))
                .flex_shrink_0()
                .child(Divider::vertical(ct).margin(2.0)),
        )
        .child(
            Button::new("broadcast-close-bar", view.msg(CoreKey::CommonClose), ct)
                .variant(ButtonVariant::Ghost)
                .size(ControlSize::Xs)
                .icon(IconName::Close)
                .motion(motion)
                .on_click(dispatch_msg(sink, BroadcastMessage::CloseMode)),
        );

    // Target selector chip wrap list
    let mut target_row = div()
        .w_full()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(5.0));

    if targets.is_empty() {
        target_row = target_row.child(
            div()
                .text_size(ui_rem(11.0))
                .text_color(ct.text_muted)
                .child(view.msg(BroadcastKey::BarNoTargets)),
        );
    } else {
        for target in &targets {
            let selected = state.selected_sessions.contains(&target.session_id);
            target_row = target_row.child(render_target_chip(
                target,
                selected,
                multi_window,
                target.window_id == view.window_id,
                ct,
                motion,
                sink,
            ));
        }
    }

    // Bounded scrollable target chips prevent swallowing terminal height
    let targets_scroll = div()
        .id("broadcast-targets-scroll")
        .w_full()
        .max_h(ui_rem(78.0))
        .overflow_y_scroll()
        .child(target_row)
        .smooth_scroll();

    let mut bar = div()
        .id("pawsh-broadcast-bar")
        .relative()
        .w_full()
        .flex_shrink_0()
        .overflow_hidden()
        .px(ui_rem(12.0))
        .py(ui_rem(8.0))
        .bg(theme.status_bar_bg)
        .border_t_1()
        .border_color(if prod_count > 0 {
            theme.danger_border()
        } else {
            ct.border_divider
        })
        .flex()
        .flex_col()
        .gap(ui_rem(6.0))
        .child(AcrylicBackdrop::new(
            AcrylicSurfaceKind::DockedPanel,
            theme.status_bar_bg,
            ct,
        ))
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .flex_wrap()
                .gap(ui_rem(8.0))
                .child(header_left)
                .child(quick_actions),
        )
        .child(targets_scroll);

    // Production safety guard banner (shown when any prod target is selected)
    if state.config.require_prod_confirm && prod_count > 0 {
        let warn_msg = if state.prod_confirmed {
            view.fmt(BroadcastKey::bar_prod_confirmed(prod_count))
        } else {
            view.fmt(BroadcastKey::bar_prod_warning(prod_count))
        };
        let confirm_label = if state.prod_confirmed {
            view.msg(BroadcastKey::BarProdArmed)
        } else {
            view.msg(BroadcastKey::BarProdConfirm)
        };

        bar = bar.child(
            div()
                .w_full()
                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                    cx.stop_propagation();
                })
                .child(
                    Banner::new("broadcast-prod-banner", warn_msg, ct)
                        .tone(if state.prod_confirmed {
                            Tone::Warning
                        } else {
                            Tone::Danger
                        })
                        .icon(IconName::ShieldAlert)
                        .action(
                            confirm_label,
                            dispatch_msg(sink, BroadcastMessage::ToggleProdConfirmed),
                        )
                        .motion(motion),
                ),
        );
    }

    // Unified command input box (TextInput with full TextEditState selection/clipboard) + Send / Ctrl+C / Clear controls
    let placeholder = if selected_count == 0 {
        view.msg(BroadcastKey::BarPlaceholderEmpty)
    } else {
        view.fmt(BroadcastKey::bar_placeholder(selected_count))
    };

    let sel_sink = Rc::clone(sink);
    let command_input = div()
        .flex_1()
        .min_w(px(0.0))
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .child(
            TextInput::from_state("broadcast-command-input", &state.input_edit, ct)
                .placeholder(placeholder)
                .focused(state.input_focused)
                .invalid(prod_blocked)
                .monospace(true)
                .size(ControlSize::Sm)
                .leading_icon(IconName::Terminal)
                .clear_icon(IconName::Close)
                .clear_tooltip(view.msg(CoreKey::CommonClear))
                .motion(motion)
                .on_focus(dispatch_msg(sink, BroadcastMessage::FocusInput))
                .on_selection_change(move |anchor, cursor, window, cx| {
                    sel_sink(
                        ACTIONS.message(BroadcastMessage::SetSelection { anchor, cursor }),
                        window,
                        cx,
                    );
                })
                .on_clear(dispatch_msg(sink, BroadcastMessage::ClearInput)),
        );

    let send_targets = targets.clone();
    let ctrl_c_targets = targets;
    let can_send = selected_count > 0 && !prod_blocked;
    let show_clear_btn = view.viewport_metrics().is_at_least_design_width(680.0);

    let send_btn = div()
        .flex_shrink_0()
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .child(
            Button::new("broadcast-send-btn", view.msg(BroadcastKey::BarSend), ct)
                .variant(if prod_count > 0 && state.prod_confirmed {
                    ButtonVariant::Danger
                } else {
                    ButtonVariant::Primary
                })
                .size(ControlSize::Sm)
                .icon(IconName::Send)
                .disabled(!can_send)
                .motion(motion)
                .on_click(dispatch_msg(
                    sink,
                    BroadcastMessage::SendCurrentInput {
                        targets: send_targets,
                        append_cr: true,
                    },
                )),
        );

    let ctrl_c_btn = div()
        .flex_shrink_0()
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .child(
            Button::new("broadcast-ctrl-c-btn", view.msg(BroadcastKey::BarCtrlC), ct)
                .variant(ButtonVariant::DangerOutline)
                .size(ControlSize::Sm)
                .disabled(!can_send)
                .motion(motion)
                .on_click(dispatch_msg(
                    sink,
                    BroadcastMessage::SendRawBytes {
                        targets: ctrl_c_targets,
                        bytes: vec![0x03],
                    },
                )),
        );

    let clear_btn = div()
        .flex_shrink_0()
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .child(
            Button::new(
                "broadcast-clear-input-btn",
                view.msg(CoreKey::CommonClear),
                ct,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Sm)
            .disabled(state.input_buffer.is_empty())
            .motion(motion)
            .on_click(dispatch_msg(sink, BroadcastMessage::ClearInput)),
        );

    let mut input_row = div()
        .w_full()
        .overflow_hidden()
        .flex()
        .items_center()
        .gap(px(6.0))
        .child(command_input)
        .child(send_btn)
        .child(ctrl_c_btn);
    if show_clear_btn {
        input_row = input_row.child(clear_btn);
    }

    bar.child(Divider::horizontal(ct).margin(0.0))
        .child(input_row)
}

#[allow(
    clippy::too_many_arguments,
    reason = "UI helper takes target metadata, selection flags, theme, motion, and action sink"
)]
fn render_target_chip(
    target: &BroadcastTargetInfo,
    selected: bool,
    multi_window: bool,
    is_current_window: bool,
    ct: &ComponentTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = *ct;
    let session_key = target.session_id.as_u64();
    let is_prod = is_prod_env_tag(target.env_tag.as_deref());
    let chip_tone = if is_prod { Tone::Danger } else { Tone::Accent };
    let (active_bg, active_fg, active_border) = theme.tone_colors(chip_tone);
    let inactive_bg = theme.control_bg;
    let inactive_border = theme.border_subtle;
    let hover_bg = if selected {
        active_fg.alpha(if theme.is_light { 0.19 } else { 0.22 })
    } else {
        theme.control_hover
    };
    let hover_fg = theme.text;
    let pressed_bg = if selected {
        active_fg.alpha(if theme.is_light { 0.25 } else { 0.28 })
    } else {
        theme.control_active
    };
    let connected = target.connected;
    let allow_detent = !motion.effective_reduced_motion();

    let display_label = if multi_window && !is_current_window {
        format!("{} · {}", target.window_title, target.label)
    } else {
        target.label.clone()
    };
    let env_tag = target
        .env_tag
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_uppercase);

    let on_toggle = dispatch_msg(sink, BroadcastMessage::ToggleTarget(target.session_id));
    let target_val = if selected { 1.0 } else { 0.0 };

    with_motion_value(
        ("broadcast-target-motion", session_key),
        div(),
        target_val,
        &motion,
        SpringPreset::Snappy,
        MotionTokens::DEFAULT.micro,
        move |root, t| {
            let t = t.clamp(0.0, 1.0);
            let base_bg = lerp_hsla(inactive_bg, active_bg, t);
            let border = lerp_hsla(inactive_border, active_border, t);
            let base_label_fg = lerp_hsla(theme.text_muted, theme.text, t);
            let chip_label = display_label.clone();

            let chip = with_hover_motion(
                ("broadcast-target-hover", session_key),
                true,
                &motion,
                move |hover_t| {
                    let bg = lerp_hsla(base_bg, hover_bg, hover_t);
                    let label_fg = lerp_hsla(base_label_fg, hover_fg, hover_t);
                    let mut chip = root
                        .id(("broadcast-target", session_key))
                        .h(ui_rem(22.0))
                        .max_w(ui_rem(220.0))
                        .flex_shrink_0()
                        .overflow_hidden()
                        .px(ui_rem(7.0))
                        .rounded(ui_rem(theme.radius_sm))
                        .bg(bg)
                        .border_1()
                        .border_color(border)
                        .flex()
                        .items_center()
                        .gap(ui_rem(5.0))
                        .text_size(ui_rem(11.0))
                        .font_weight(if selected {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(label_fg)
                        .cursor_pointer()
                        .active(move |s| {
                            let styled = s.bg(pressed_bg);
                            if allow_detent {
                                styled.relative().top(px(0.5))
                            } else {
                                styled
                            }
                        })
                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        .on_click(move |_, window, cx| {
                            on_toggle(window, cx);
                        });
                    if !connected {
                        chip = chip.child(StatusDot::from_tone(Tone::Neutral, &theme).size(5.0));
                    }
                    chip = chip.child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .whitespace_nowrap()
                            .truncate()
                            .child(chip_label),
                    );

                    if let Some(tag) = env_tag {
                        let tag_fg = if is_prod { theme.danger } else { theme.warning };
                        chip = chip.child(
                            div()
                                .flex_shrink_0()
                                .max_w(ui_rem(72.0))
                                .truncate()
                                .text_size(ui_rem(10.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(tag_fg)
                                .child(tag),
                        );
                    }
                    chip
                },
            );

            div().flex_shrink_0().child(chip)
        },
    )
    .channel(MotionChannel::Control)
    .into_any_element()
}

/// Renders a subtle non-interactive `"BROADCAST"` indicator pill on every pane currently selected
/// as a broadcast target (positioned at top-left so it never collides with top-right command block
/// pills or the right scrollbar).
pub fn render_pane_broadcast_overlay(
    state: &BroadcastState,
    ctx: &PaneOverlayContext<'_>,
    view: &WorkspaceRenderView<'_>,
) -> Vec<AnyElement> {
    if !state.broadcast_open || !state.selected_sessions.contains(&ctx.session_id) {
        return Vec::new();
    }

    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();
    let is_prod = is_prod_env_tag(ctx.target.env_tag.as_deref());
    let tone = if is_prod { Tone::Danger } else { Tone::Accent };
    let badge_rgb = if is_prod {
        theme.palette.colors.danger
    } else {
        theme.palette.colors.accent
    };

    vec![
        // Subtle top accent hairline marking active broadcast target
        div()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(px(2.0))
            .bg(rgb_to_hsla(badge_rgb, 0.72))
            .motion_enter(
                ("broadcast-pane-hairline", ctx.pane_id.as_u64()),
                &motion,
                TransitionPreset::Fade,
            ),
        // Compact non-interactive top-left badge pill backed by an opaque/frosted elevated plate
        // so terminal output beneath never reduces legibility (clear of right scrollbar & block pills)
        div()
            .absolute()
            .top(px(6.0))
            .left(px(10.0))
            .rounded(px(ct.radius_xs + 1.0))
            .bg(rgb_to_hsla(
                theme.palette.colors.elevated,
                if theme.palette.is_light { 0.94 } else { 0.90 },
            ))
            .shadow(ct.control_shadow())
            .child(
                Badge::new(view.msg(BroadcastKey::OverlayBadge), ct)
                    .tone(tone)
                    .bordered(true)
                    .size(ControlSize::Xs)
                    .icon(IconName::Radio),
            )
            .motion_enter(
                ("broadcast-pane-badge", ctx.pane_id.as_u64()),
                &motion,
                TransitionPreset::Fade,
            ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn broadcast_bar_presence_snaps_on_low_end_and_off() {
        for policy in [MotionPolicy::low_end(), MotionPolicy::instant()] {
            let mut ctrl = PresenceController::new(false, &policy);
            ctrl.set_open(true);
            assert!(ctrl.is_visible());
            assert!(!ctrl.is_animating());
            assert_eq!(ctrl.phase(), PresencePhase::Entered);

            ctrl.set_open(false);
            assert!(!ctrl.is_visible());
            assert_eq!(ctrl.phase(), PresencePhase::Hidden);
        }

        let balanced = MotionPolicy::balanced();
        assert!(balanced.should_animate_panel());
        let mut ctrl = PresenceController::new(false, &balanced);
        ctrl.set_open(true);
        assert!(ctrl.is_animating());
        assert_eq!(ctrl.phase(), PresencePhase::Entering);
    }
}
