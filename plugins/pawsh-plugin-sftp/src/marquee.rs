//! GPUI 0.3 marquee (rubber-band) box selection container wrapping a virtualized SFTP file list.
//!
//! Coordinates seamlessly with:
//! - Row single-click, double-click, Ctrl/Cmd+Click, and Shift+Click
//! - Row right-click context menus (and empty-space right-click menus)
//! - Existing row `[icon + filename]` GPUI drag-and-drop (`RemoteDragPayload`)
//! - `VirtualList` smooth scrolling and edge auto-scrolling during marquee drags

use crate::selection::{ContentRect, MarqueeSelectionMode, SelectionModifiers, UniformListLayout};
use gpui_kit::{
    AnyElement, App, BorderStyle, Bounds, ContentMask, Corners, DispatchPhase, Edges, Element,
    ElementId, GlobalElementId, Hitbox, HitboxBehavior, Hsla, InspectorElementId, LayoutId,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Window, point, px,
    quad, size,
};
use pawsh_ui::components::VirtualScrollHandle;
use pawsh_ui::ui_rem;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Uniform design-unit row height matching compact SFTP file list rows (`29px` at 100% UI scale).
pub(crate) const FILE_ROW_HEIGHT_DESIGN: f32 = 29.0;
/// Inter-row vertical gap matching `VirtualList::row_gap(px(1.0))`.
pub(crate) const FILE_LIST_ROW_GAP_PX: f32 = 1.0;
/// Horizontal padding matching `VirtualList::px(px(3.0))`.
pub(crate) const FILE_LIST_PAD_X_PX: f32 = 3.0;
/// Vertical padding matching `VirtualList::py(px(2.0))`.
pub(crate) const FILE_LIST_PAD_Y_PX: f32 = 2.0;

const MARQUEE_DRAG_THRESHOLD_PX: f32 = 4.0;
const MARQUEE_EDGE_SCROLL_MARGIN_PX: f32 = 22.0;
const MARQUEE_EDGE_SCROLL_MAX_STEP_PX: f32 = 14.0;

type MarqueeUpdateCallback =
    Rc<dyn Fn(&[usize], &[usize], MarqueeSelectionMode, &mut Window, &mut App)>;
type EmptyClickCallback = Rc<dyn Fn(&mut Window, &mut App)>;
type EmptyRightClickCallback = Rc<dyn Fn(Point<Pixels>, &mut Window, &mut App)>;
type ChildBuilder =
    Box<dyn FnOnce(&VirtualScrollHandle, Rc<Cell<bool>>, Rc<Cell<bool>>) -> AnyElement>;

#[derive(Clone, Debug)]
struct MarqueeGesture {
    start_window: Point<Pixels>,
    start_local_x: f32,
    start_content_y: f32,
    current_local_x: f32,
    current_content_y: f32,
    active: bool,
    mods: SelectionModifiers,
    mode: MarqueeSelectionMode,
    base_selected_indices: Vec<usize>,
    last_emitted_hits: Option<Vec<usize>>,
    started_on_empty_space: bool,
}

struct MarqueePersistentState {
    scroll_handle: VirtualScrollHandle,
    drag_origin_hit: Rc<Cell<bool>>,
    suppress_click: Rc<Cell<bool>>,
    gesture: Rc<RefCell<Option<MarqueeGesture>>>,
}

impl Default for MarqueePersistentState {
    fn default() -> Self {
        Self {
            scroll_handle: VirtualScrollHandle::new(),
            drag_origin_hit: Rc::new(Cell::new(false)),
            suppress_click: Rc::new(Cell::new(false)),
            gesture: Rc::new(RefCell::new(None)),
        }
    }
}

pub(crate) struct MarqueeFrameState {
    child: AnyElement,
    scroll_handle: VirtualScrollHandle,
    drag_origin_hit: Rc<Cell<bool>>,
    suppress_click: Rc<Cell<bool>>,
    gesture: Rc<RefCell<Option<MarqueeGesture>>>,
}

pub(crate) struct MarqueePrepaintState {
    hitbox: Hitbox,
}

/// Interactive wrapper element providing Windows Explorer-style rubber-band marquee selection,
/// empty-space click clearing, and empty-space right-click handling over an SFTP file list.
pub(crate) struct MarqueeFileListElement {
    id: ElementId,
    row_count: usize,
    initially_selected: Rc<[bool]>,
    marquee_fill: Hsla,
    marquee_border: Hsla,
    marquee_enabled: bool,
    on_marquee_update: MarqueeUpdateCallback,
    on_empty_click: EmptyClickCallback,
    on_empty_right_click: EmptyRightClickCallback,
    build_child: Option<ChildBuilder>,
}

impl MarqueeFileListElement {
    #[allow(
        clippy::too_many_arguments,
        reason = "marquee file list wrapper accepts element id, row metadata, theme colors, callbacks, and child list builder"
    )]
    pub(crate) fn new(
        id: impl Into<ElementId>,
        row_count: usize,
        initially_selected: Rc<[bool]>,
        marquee_fill: Hsla,
        marquee_border: Hsla,
        marquee_enabled: bool,
        on_marquee_update: impl Fn(&[usize], &[usize], MarqueeSelectionMode, &mut Window, &mut App)
        + 'static,
        on_empty_click: impl Fn(&mut Window, &mut App) + 'static,
        on_empty_right_click: impl Fn(Point<Pixels>, &mut Window, &mut App) + 'static,
        build_child: impl FnOnce(&VirtualScrollHandle, Rc<Cell<bool>>, Rc<Cell<bool>>) -> AnyElement
        + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            row_count,
            initially_selected,
            marquee_fill,
            marquee_border,
            marquee_enabled,
            on_marquee_update: Rc::new(on_marquee_update),
            on_empty_click: Rc::new(on_empty_click),
            on_empty_right_click: Rc::new(on_empty_right_click),
            build_child: Some(Box::new(build_child)),
        }
    }
}

impl Element for MarqueeFileListElement {
    type RequestLayoutState = MarqueeFrameState;
    type PrepaintState = MarqueePrepaintState;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        global_id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let persistent = if let Some(gid) = global_id {
            window.with_element_state::<Rc<MarqueePersistentState>, _>(gid, |prev, _window| {
                let st = prev.unwrap_or_else(|| Rc::new(MarqueePersistentState::default()));
                (Rc::clone(&st), st)
            })
        } else {
            Rc::new(MarqueePersistentState::default())
        };

        let mut child = self
            .build_child
            .take()
            .expect("MarqueeFileListElement child builder present")(
            &persistent.scroll_handle,
            Rc::clone(&persistent.drag_origin_hit),
            Rc::clone(&persistent.suppress_click),
        );
        let layout_id = child.request_layout(window, cx);

        (
            layout_id,
            MarqueeFrameState {
                child,
                scroll_handle: persistent.scroll_handle.clone(),
                drag_origin_hit: Rc::clone(&persistent.drag_origin_hit),
                suppress_click: Rc::clone(&persistent.suppress_click),
                gesture: Rc::clone(&persistent.gesture),
            },
        )
    }

    fn prepaint(
        &mut self,
        _global_id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        // Insert container hitbox BEFORE child prepaint so child rows & action buttons sit above
        // it, while portaled modals & context menus rendered later occlude it cleanly.
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        state.child.prepaint(window, cx);
        MarqueePrepaintState { hitbox }
    }

    fn paint(
        &mut self,
        _global_id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let row_h_px =
            f32::from(ui_rem(FILE_ROW_HEIGHT_DESIGN).to_pixels(window.rem_size())).max(1.0);
        let layout = UniformListLayout {
            pad_left: FILE_LIST_PAD_X_PX,
            pad_right: FILE_LIST_PAD_X_PX,
            pad_top: FILE_LIST_PAD_Y_PX,
            list_width: f32::from(bounds.size.width).max(0.0),
            row_height: row_h_px,
            row_gap: FILE_LIST_ROW_GAP_PX,
            row_count: self.row_count,
        };

        // 1. Register Bubble MouseDown listeners BEFORE `state.child.paint` so in GPUI's LIFO
        //    Bubble dispatch, child row buttons, right-click handlers, and drag handles run first.
        let down_hitbox = prepaint.hitbox.clone();
        let down_scroll = state.scroll_handle.clone();
        let down_drag_hit = Rc::clone(&state.drag_origin_hit);
        let down_gesture = Rc::clone(&state.gesture);
        let down_selected = Rc::clone(&self.initially_selected);
        let marquee_enabled = self.marquee_enabled;
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, _cx| {
            if event.button != MouseButton::Left {
                return;
            }
            if phase == DispatchPhase::Capture {
                // Start every left mouse press with a clean drag-handle flag so a stopped event
                // can never leave stale state for the next click.
                down_drag_hit.set(false);
                return;
            }
            if phase != DispatchPhase::Bubble {
                return;
            }
            let hit_drag_handle = down_drag_hit.replace(false);
            if !down_hitbox.is_hovered(window) || !marquee_enabled || hit_drag_handle {
                *down_gesture.borrow_mut() = None;
                return;
            }
            // Never arm marquee selection on double-click or higher.
            if event.click_count >= 2 {
                *down_gesture.borrow_mut() = None;
                return;
            }
            let scroll_top = (-f32::from(down_scroll.offset().y)).max(0.0);
            let local_x = f32::from(event.position.x - bounds.origin.x);
            let local_y = f32::from(event.position.y - bounds.origin.y);
            let content_y = local_y + scroll_top;
            let started_on_empty_space =
                layout.row_count == 0 || content_y > layout.content_bottom();
            let mods = SelectionModifiers::from_gpui(event.modifiers);
            let mode = MarqueeSelectionMode::from_modifiers(mods);
            let base_selected_indices: Vec<usize> = down_selected
                .iter()
                .enumerate()
                .filter_map(|(i, &sel)| sel.then_some(i))
                .collect();

            *down_gesture.borrow_mut() = Some(MarqueeGesture {
                start_window: event.position,
                start_local_x: local_x,
                start_content_y: content_y,
                current_local_x: local_x,
                current_content_y: content_y,
                active: false,
                mods,
                mode,
                base_selected_indices,
                last_emitted_hits: None,
                started_on_empty_space,
            });
        });

        let rdown_hitbox = prepaint.hitbox.clone();
        let rdown_gesture = Rc::clone(&state.gesture);
        let rdown_cb = Rc::clone(&self.on_empty_right_click);
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble || event.button != MouseButton::Right {
                return;
            }
            if !rdown_hitbox.is_hovered(window) {
                return;
            }
            *rdown_gesture.borrow_mut() = None;
            cx.stop_propagation();
            rdown_cb(event.position, window, cx);
        });

        // 2. Paint child VirtualList and all rows.
        state.child.paint(window, cx);

        // 3. Paint the semi-transparent marquee selection rectangle ON TOP of the rows.
        if let Some(ref g) = *state.gesture.borrow()
            && g.active
        {
            let scroll_top = (-f32::from(state.scroll_handle.offset().y)).max(0.0);
            let list_w = f32::from(bounds.size.width).max(0.0);
            let list_h = f32::from(bounds.size.height).max(0.0);
            let x0 = g.start_local_x.clamp(0.0, list_w);
            let x1 = g.current_local_x.clamp(0.0, list_w);
            let y0 = (g.start_content_y - scroll_top).clamp(0.0, list_h);
            let y1 = (g.current_content_y - scroll_top).clamp(0.0, list_h);
            let rect = ContentRect::from_points(x0, y0, x1, y1);
            if rect.width() >= 1.0 && rect.height() >= 1.0 {
                let marquee_bounds = Bounds::new(
                    bounds.origin + point(px(rect.left), px(rect.top)),
                    size(px(rect.width()), px(rect.height())),
                );
                window.with_content_mask(Some(ContentMask { bounds }), |window| {
                    window.paint_quad(quad(
                        marquee_bounds,
                        Corners::all(px(2.0)),
                        self.marquee_fill,
                        Edges::all(px(1.0)),
                        self.marquee_border,
                        BorderStyle::Solid,
                    ));
                });
            }
        }

        // 4. Register Capture MouseMove & MouseUp listeners so dragging tracks smoothly even
        //    outside the list bounds and auto-scrolls near the top/bottom viewport edges.
        let move_gesture = Rc::clone(&state.gesture);
        let move_scroll = state.scroll_handle.clone();
        let move_cb = Rc::clone(&self.on_marquee_update);
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            if phase != DispatchPhase::Capture {
                return;
            }
            let emit_payload: Option<(Vec<usize>, Vec<usize>, MarqueeSelectionMode)>;
            let should_refresh: bool;
            let should_stop: bool;
            {
                let mut g_ref = move_gesture.borrow_mut();
                let Some(g) = g_ref.as_mut() else {
                    return;
                };
                if cx.has_active_drag() || event.pressed_button != Some(MouseButton::Left) {
                    let was_active = g.active;
                    *g_ref = None;
                    if was_active {
                        window.refresh();
                    }
                    return;
                }

                let dx = f32::from(event.position.x - g.start_window.x);
                let dy = f32::from(event.position.y - g.start_window.y);
                if !g.active {
                    if dx.hypot(dy) < MARQUEE_DRAG_THRESHOLD_PX {
                        return;
                    }
                    g.active = true;
                }

                // Auto-scroll smoothly when dragging near the top or bottom edge of the list.
                let list_top = f32::from(bounds.origin.y);
                let list_bottom = f32::from(bounds.bottom());
                let cur_y = f32::from(event.position.y);
                let max_scroll = f32::from(move_scroll.max_offset().y).max(0.0);
                if max_scroll > 0.0 {
                    let cur_off_y = f32::from(move_scroll.offset().y);
                    let delta = if cur_y < list_top + MARQUEE_EDGE_SCROLL_MARGIN_PX {
                        let depth = ((list_top + MARQUEE_EDGE_SCROLL_MARGIN_PX - cur_y)
                            / MARQUEE_EDGE_SCROLL_MARGIN_PX)
                            .clamp(0.0, 2.0);
                        (depth * MARQUEE_EDGE_SCROLL_MAX_STEP_PX)
                            .min(MARQUEE_EDGE_SCROLL_MAX_STEP_PX)
                    } else if cur_y > list_bottom - MARQUEE_EDGE_SCROLL_MARGIN_PX {
                        let depth = ((cur_y - (list_bottom - MARQUEE_EDGE_SCROLL_MARGIN_PX))
                            / MARQUEE_EDGE_SCROLL_MARGIN_PX)
                            .clamp(0.0, 2.0);
                        -(depth * MARQUEE_EDGE_SCROLL_MAX_STEP_PX)
                            .min(MARQUEE_EDGE_SCROLL_MAX_STEP_PX)
                    } else {
                        0.0
                    };
                    if delta.abs() > 0.1 {
                        let next_y = (cur_off_y + delta).clamp(-max_scroll, 0.0);
                        move_scroll.set_offset(point(px(0.0), px(next_y)));
                    }
                }

                let scroll_top = (-f32::from(move_scroll.offset().y)).max(0.0);
                let list_w = f32::from(bounds.size.width).max(0.0);
                let list_h = f32::from(bounds.size.height).max(0.0);
                g.current_local_x =
                    f32::from(event.position.x - bounds.origin.x).clamp(0.0, list_w);
                let clamped_y = f32::from(event.position.y - bounds.origin.y).clamp(0.0, list_h);
                g.current_content_y = clamped_y + scroll_top;

                let content_rect = ContentRect::from_points(
                    g.start_local_x,
                    g.start_content_y,
                    g.current_local_x,
                    g.current_content_y,
                );
                let hits = layout.intersecting_rows(&content_rect);
                if g.last_emitted_hits.as_ref() == Some(&hits) {
                    emit_payload = None;
                } else {
                    g.last_emitted_hits = Some(hits.clone());
                    emit_payload = Some((g.base_selected_indices.clone(), hits, g.mode));
                }
                should_refresh = true;
                should_stop = true;
            }

            if should_stop {
                cx.stop_propagation();
            }
            if let Some((base, hits, mode)) = emit_payload {
                move_cb(&base, &hits, mode, window, cx);
            }
            if should_refresh {
                window.refresh();
            }
        });

        let up_gesture = Rc::clone(&state.gesture);
        let up_suppress = Rc::clone(&state.suppress_click);
        let up_empty_click = Rc::clone(&self.on_empty_click);
        window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
            if phase != DispatchPhase::Capture || event.button != MouseButton::Left {
                return;
            }
            let Some(g) = up_gesture.borrow_mut().take() else {
                return;
            };
            if g.active {
                up_suppress.set(true);
                let reset_suppress = Rc::clone(&up_suppress);
                window.defer(cx, move |_, _| {
                    reset_suppress.set(false);
                });
                cx.stop_propagation();
                window.refresh();
            } else if g.started_on_empty_space && !g.mods.toggle && !g.mods.range {
                up_empty_click(window, cx);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{
        AppContext as _, Context, InteractiveElement, IntoElement, Modifiers, ParentElement,
        PlatformInput, Render, SharedString, StatefulInteractiveElement, Styled, div,
    };
    use pawsh_ui::components::VirtualList;
    use pawsh_ui::motion::MotionPolicy;
    use std::cell::RefCell;

    struct MarqueeHarness {
        selected: Rc<RefCell<Vec<usize>>>,
        clicked_rows: Rc<RefCell<Vec<usize>>>,
        empty_clicks: Rc<Cell<usize>>,
        empty_right_clicks: Rc<Cell<usize>>,
        last_mode: Rc<Cell<Option<MarqueeSelectionMode>>>,
    }

    impl Render for MarqueeHarness {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let row_count = 5;
            let sel_rc = Rc::clone(&self.selected);
            let clicked_rc = Rc::clone(&self.clicked_rows);
            let empty_rc = Rc::clone(&self.empty_clicks);
            let rclick_rc = Rc::clone(&self.empty_right_clicks);
            let mode_rc = Rc::clone(&self.last_mode);

            let flags: Rc<[bool]> = {
                let cur = self.selected.borrow();
                (0..row_count)
                    .map(|i| cur.contains(&i))
                    .collect::<Vec<_>>()
                    .into()
            };

            div()
                .size_full()
                .flex()
                .flex_col()
                .child(MarqueeFileListElement::new(
                    "test-marquee",
                    row_count,
                    flags,
                    gpui_kit::hsla(0.6, 0.8, 0.5, 0.16),
                    gpui_kit::hsla(0.6, 0.8, 0.5, 0.75),
                    true,
                    move |base, hits, mode, _window, _cx| {
                        mode_rc.set(Some(mode));
                        let mut next: Vec<usize> = match mode {
                            MarqueeSelectionMode::Replace => hits.to_vec(),
                            MarqueeSelectionMode::Add => {
                                let mut v = base.to_vec();
                                for &h in hits {
                                    if !v.contains(&h) {
                                        v.push(h);
                                    }
                                }
                                v.sort_unstable();
                                v
                            }
                            MarqueeSelectionMode::Toggle => {
                                let mut v = base.to_vec();
                                for &h in hits {
                                    if let Some(pos) = v.iter().position(|&x| x == h) {
                                        v.remove(pos);
                                    } else {
                                        v.push(h);
                                    }
                                }
                                v.sort_unstable();
                                v
                            }
                        };
                        next.sort_unstable();
                        *sel_rc.borrow_mut() = next;
                    },
                    move |_window, _cx| {
                        empty_rc.set(empty_rc.get() + 1);
                    },
                    move |_pos, _window, _cx| {
                        rclick_rc.set(rclick_rc.get() + 1);
                    },
                    move |scroll_handle, drag_origin_hit, suppress_click| {
                        VirtualList::uniform_item(
                            "test-marquee-vlist",
                            row_count,
                            ui_rem(FILE_ROW_HEIGHT_DESIGN),
                            move |idx, _, _| {
                                let clicked = Rc::clone(&clicked_rc);
                                let suppress = Rc::clone(&suppress_click);
                                let drag_flag = Rc::clone(&drag_origin_hit);
                                div()
                                    .id(ElementId::NamedInteger(
                                        SharedString::new_static("test-row"),
                                        idx as u64,
                                    ))
                                    .w_full()
                                    .h_full()
                                    .flex()
                                    .items_center()
                                    .on_click(move |_, _, _| {
                                        if !suppress.get() {
                                            clicked.borrow_mut().push(idx);
                                        }
                                    })
                                    .child(
                                        div()
                                            .id(ElementId::NamedInteger(
                                                SharedString::new_static("test-drag-zone"),
                                                idx as u64,
                                            ))
                                            .w(px(60.0))
                                            .h_full()
                                            .on_mouse_down(MouseButton::Left, move |_, _, _| {
                                                drag_flag.set(true);
                                            }),
                                    )
                                    .into_any_element()
                            },
                        )
                        .track_scroll(scroll_handle)
                        .row_gap(px(FILE_LIST_ROW_GAP_PX))
                        .motion(MotionPolicy::instant())
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .px(px(FILE_LIST_PAD_X_PX))
                        .py(px(FILE_LIST_PAD_Y_PX))
                        .into_any_element()
                    },
                ))
        }
    }

    #[gpui_kit::test]
    fn gpui_marquee_drag_selects_intersecting_rows_suppresses_click_and_respects_drag_handle(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        let selected = Rc::new(RefCell::new(Vec::new()));
        let clicked_rows = Rc::new(RefCell::new(Vec::new()));
        let empty_clicks = Rc::new(Cell::new(0));
        let empty_right_clicks = Rc::new(Cell::new(0));
        let last_mode = Rc::new(Cell::new(None));

        let window = cx.open_window(size(px(360.0), px(320.0)), |_window, _cx| MarqueeHarness {
            selected: Rc::clone(&selected),
            clicked_rows: Rc::clone(&clicked_rows),
            empty_clicks: Rc::clone(&empty_clicks),
            empty_right_clicks: Rc::clone(&empty_right_clicks),
            last_mode: Rc::clone(&last_mode),
        });
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();

        let dispatch = |cx: &mut gpui_kit::TestAppContext, ev: PlatformInput| {
            cx.update_window(window.into(), |_, window, cx| {
                window.dispatch_event(ev, cx);
            })
            .unwrap();
        };
        let redraw = |cx: &mut gpui_kit::TestAppContext| {
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
                .unwrap();
        };

        // 1. Marquee drag from empty space (x=200, y=260) up to row 1 (x=120, y=45) -> hits rows 1..=4.
        dispatch(
            cx,
            PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Left,
                position: point(px(200.0), px(260.0)),
                modifiers: Modifiers::default(),
                click_count: 1,
                first_mouse: false,
            }),
        );
        dispatch(
            cx,
            PlatformInput::MouseMove(MouseMoveEvent {
                position: point(px(120.0), px(45.0)),
                pressed_button: Some(MouseButton::Left),
                modifiers: Modifiers::default(),
            }),
        );
        // Redraw mid-drag to exercise rubber-band quad painting!
        redraw(cx);
        dispatch(
            cx,
            PlatformInput::MouseUp(MouseUpEvent {
                button: MouseButton::Left,
                position: point(px(120.0), px(45.0)),
                modifiers: Modifiers::default(),
                click_count: 1,
            }),
        );
        redraw(cx);

        assert_eq!(*selected.borrow(), vec![1, 2, 3, 4]);
        assert_eq!(last_mode.get(), Some(MarqueeSelectionMode::Replace));
        assert!(
            clicked_rows.borrow().is_empty(),
            "releasing an active marquee drag over row 1 must not trigger row 1 on_click"
        );

        // 2. Ctrl+drag marquee over rows 0..=2 toggles row 0 ON and rows 1..=2 OFF -> [0, 3, 4].
        let ctrl_mods = Modifiers {
            control: true,
            ..Modifiers::default()
        };
        dispatch(
            cx,
            PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Left,
                position: point(px(180.0), px(10.0)),
                modifiers: ctrl_mods,
                click_count: 1,
                first_mouse: false,
            }),
        );
        dispatch(
            cx,
            PlatformInput::MouseMove(MouseMoveEvent {
                position: point(px(140.0), px(70.0)),
                pressed_button: Some(MouseButton::Left),
                modifiers: ctrl_mods,
            }),
        );
        dispatch(
            cx,
            PlatformInput::MouseUp(MouseUpEvent {
                button: MouseButton::Left,
                position: point(px(140.0), px(70.0)),
                modifiers: ctrl_mods,
                click_count: 1,
            }),
        );
        redraw(cx);

        assert_eq!(*selected.borrow(), vec![0, 3, 4]);
        assert_eq!(last_mode.get(), Some(MarqueeSelectionMode::Toggle));

        // 3. Starting drag inside the leading 60px drag-out handle must NOT trigger marquee!
        dispatch(
            cx,
            PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Left,
                position: point(px(20.0), px(15.0)),
                modifiers: Modifiers::default(),
                click_count: 1,
                first_mouse: false,
            }),
        );
        dispatch(
            cx,
            PlatformInput::MouseMove(MouseMoveEvent {
                position: point(px(20.0), px(120.0)),
                pressed_button: Some(MouseButton::Left),
                modifiers: Modifiers::default(),
            }),
        );
        dispatch(
            cx,
            PlatformInput::MouseUp(MouseUpEvent {
                button: MouseButton::Left,
                position: point(px(20.0), px(120.0)),
                modifiers: Modifiers::default(),
                click_count: 1,
            }),
        );
        redraw(cx);
        assert_eq!(
            *selected.borrow(),
            vec![0, 3, 4],
            "dragging from filename drag handle must preserve selection instead of starting marquee"
        );

        // 4. Plain click on empty space below rows clears selection via on_empty_click.
        dispatch(
            cx,
            PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Left,
                position: point(px(180.0), px(260.0)),
                modifiers: Modifiers::default(),
                click_count: 1,
                first_mouse: false,
            }),
        );
        dispatch(
            cx,
            PlatformInput::MouseUp(MouseUpEvent {
                button: MouseButton::Left,
                position: point(px(180.0), px(260.0)),
                modifiers: Modifiers::default(),
                click_count: 1,
            }),
        );
        redraw(cx);
        assert_eq!(empty_clicks.get(), 1);

        // 5. Right-click on empty space dispatches empty-space context menu callback.
        dispatch(
            cx,
            PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Right,
                position: point(px(180.0), px(260.0)),
                modifiers: Modifiers::default(),
                click_count: 1,
                first_mouse: false,
            }),
        );
        redraw(cx);
        assert_eq!(empty_right_clicks.get(), 1);
    }
}
