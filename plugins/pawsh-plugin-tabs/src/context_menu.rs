//! Z4 right-click context menus (Tab & Group) and Z5 modals (Rename / Custom Hex Color /
//! Per-Session Watermark Configurator) for `pawsh.tabs`.

use crate::ACTIONS;
use crate::config::TAB_COLOR_PRESETS;
use crate::i18n::TabsKey;
use crate::state::{
    ContextMenuState, RenameDialogState, RenameTarget, TabsMessage, TabsState,
    WatermarkDialogState, WatermarkField, strip_running_command_from_title,
};
use gpui_kit::{
    AnyElement, ElementId, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, div, point, px, size, transparent_black,
};
use pawsh_core::{SessionWatermark, format_hex_color, parse_hex_color};
use pawsh_plugin_api::{HostAction, WorkspaceHub};
use pawsh_ui::components::{
    Button, ButtonVariant, ControlSize, Divider, Modal, Popover, SectionHeader, SegmentedControl,
    SegmentedItem, SegmentedPillStyle, Slider, TextInput, ToggleRow, TooltipView,
};
use pawsh_ui::motion::{
    PopoverEdge, SmoothScrollExt, lerp_hsla, with_hover_motion, with_hover_motion_cx,
};
use pawsh_ui::ui_rem;
use pawsh_ui::{
    AnchoredOverlayRect, ChromeLayoutState, HostActionSink, ICON_SM, IconName, SliderPickHandler,
    ViewportScaleMetrics, WorkspaceRenderView, render_icon, render_icon_path, resolve_color_tag,
    rgb_to_hsla,
};
use std::rc::Rc;
use std::sync::Arc;

const MENU_WIDTH_PX: f32 = 248.0;
const TAB_MENU_EST_HEIGHT_PX: f32 = 430.0;
const GROUP_MENU_EST_HEIGHT_PX: f32 = 250.0;
const CONTEXT_MENU_EDGE_MARGIN_PX: f32 = 8.0;

const WATERMARK_OPACITY_PRESETS: [f32; 4] = [0.04, 0.06, 0.12, 0.20];
const WATERMARK_SCALE_PRESETS: [f32; 4] = [0.75, 1.0, 1.4, 1.8];

fn dispatch_msg(
    sink: &HostActionSink,
    msg: TabsMessage,
) -> impl Fn(&mut gpui_kit::Window, &mut gpui_kit::App) + 'static {
    let sink = Rc::clone(sink);
    move |window, cx| {
        sink(ACTIONS.message(msg.clone()), window, cx);
    }
}

/// Resolves `(top_inset_design, bottom_inset_design)` in `100%`-scale design units from
/// [`ChromeLayoutState`] so context menus clear scaled & compact titlebar and status bars cleanly
/// regardless of normal vs swapped Quake chrome layout.
#[inline]
pub(crate) const fn context_menu_chrome_insets(chrome: ChromeLayoutState) -> (f32, f32) {
    if chrome.swap_bars {
        (chrome.status_bar_height(), chrome.titlebar_height())
    } else {
        (chrome.titlebar_height(), chrome.status_bar_height())
    }
}

/// Computes the scale- and chrome-aware anchored viewport rect for a Tab or Group context menu.
#[inline]
pub(crate) fn compute_context_menu_rect(
    metrics: ViewportScaleMetrics,
    chrome: ChromeLayoutState,
    anchor_x: f32,
    anchor_y: f32,
    est_height_design: f32,
) -> AnchoredOverlayRect {
    let (top_inset, bottom_inset) = context_menu_chrome_insets(chrome);
    metrics.clamp_anchored_rect(
        point(px(anchor_x), px(anchor_y)),
        size(MENU_WIDTH_PX, est_height_design),
        top_inset,
        bottom_inset,
        CONTEXT_MENU_EDGE_MARGIN_PX,
    )
}

/// Renders the anchored Z4 Tab or Group right-click context menu clamped strictly inside viewport.
pub fn render_context_menu_popover(
    state: &TabsState,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> Option<AnyElement> {
    let menu = state.context_menu.as_ref()?;
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();
    let vp = view.viewport_metrics();
    let chrome = view.chrome_layout;
    let bar_bottom = chrome.titlebar_at_bottom();

    match menu {
        ContextMenuState::Tab {
            tab_id,
            session_id,
            anchor_x,
            anchor_y,
        } => {
            let tab = view.tabs.iter().find(|t| t.id == *tab_id)?;
            let is_pinned = state.is_pinned(*tab_id);
            let current_group_id = state.tab_group.get(tab_id).copied();
            let current_wm = session_id
                .and_then(|sid| state.resolve_watermark(*tab_id, sid))
                .or_else(|| {
                    state
                        .tab_watermarks
                        .get(tab_id)
                        .map(SessionWatermark::clamped)
                });
            let wm_enabled = current_wm.as_ref().is_some_and(|w| w.enabled);

            let rect = compute_context_menu_rect(
                vp,
                chrome,
                *anchor_x,
                *anchor_y,
                TAB_MENU_EST_HEIGHT_PX,
            );

            let mut pop = Popover::new("tabs-context-menu-popover", ct)
                .edge(if bar_bottom {
                    PopoverEdge::Bottom
                } else {
                    PopoverEdge::Top
                })
                .width(rect.width_design())
                .max_height(rect.max_height_design())
                .padding(6.0)
                .motion(motion);

            let mut pop_body = div()
                .id("tabs-context-menu-scroll")
                .w_full()
                .min_h(ui_rem(0.0))
                .max_h(rect.scroll_max_height)
                .overflow_y_scroll()
                .flex()
                .flex_col();

            // 1. Rename + optional Reset Auto Title
            let clean_rename_title =
                strip_running_command_from_title(&tab.title, tab.running_command.as_deref());
            pop_body = pop_body.child(menu_row(
                "tabs-ctx-rename",
                IconName::Edit.asset_path(),
                view.msg(TabsKey::MenuRename),
                false,
                ct,
                dispatch_msg(
                    sink,
                    TabsMessage::OpenRenameTab {
                        tab_id: *tab_id,
                        current_title: clean_rename_title,
                        has_custom_title: tab.has_custom_title,
                    },
                ),
            ));
            if tab.has_custom_title {
                pop_body = pop_body.child(menu_row(
                    "tabs-ctx-reset-title",
                    IconName::RotateCcw.asset_path(),
                    view.msg(TabsKey::MenuResetTitle),
                    false,
                    ct,
                    dispatch_msg(sink, TabsMessage::ResetTabTitle(*tab_id)),
                ));
            }

            // 2. Pin / Unpin
            pop_body = pop_body.child(menu_row(
                "tabs-ctx-pin",
                if is_pinned {
                    IconName::PinOff.asset_path()
                } else {
                    IconName::Pin.asset_path()
                },
                if is_pinned {
                    view.msg(TabsKey::MenuUnpin)
                } else {
                    view.msg(TabsKey::MenuPin)
                },
                false,
                ct,
                dispatch_msg(sink, TabsMessage::TogglePinTab(*tab_id)),
            ));

            // 3. Tab Color Swatches + Custom Hex + Clear
            pop_body = pop_body
                .child(Divider::horizontal(ct))
                .child(render_color_picker_row(
                    view.msg(TabsKey::MenuColor),
                    tab.color_tag.as_deref(),
                    true,
                    view,
                    sink,
                    {
                        let tid = *tab_id;
                        move |color| TabsMessage::SetTabColor { tab_id: tid, color }
                    },
                    Some(TabsMessage::OpenCustomTabColor {
                        tab_id: *tab_id,
                        current_color: tab.color_tag.clone(),
                    }),
                ));

            // 4. Per-session Watermark toggle + configure
            if !tab.is_plugin_view {
                pop_body = pop_body
                    .child(Divider::horizontal(ct))
                    .child(menu_row(
                        "tabs-ctx-wm-toggle",
                        IconName::Stamp.asset_path(),
                        if wm_enabled {
                            view.msg(TabsKey::MenuWatermarkDisable)
                        } else {
                            view.msg(TabsKey::MenuWatermarkEnable)
                        },
                        false,
                        ct,
                        dispatch_msg(
                            sink,
                            TabsMessage::QuickToggleWatermark {
                                tab_id: *tab_id,
                                session_id: *session_id,
                                fallback_title: tab.title.clone(),
                            },
                        ),
                    ))
                    .child(menu_row(
                        "tabs-ctx-wm-config",
                        IconName::Sliders.asset_path(),
                        view.msg(TabsKey::MenuWatermarkConfigure),
                        false,
                        ct,
                        dispatch_msg(
                            sink,
                            TabsMessage::OpenWatermarkModal {
                                tab_id: *tab_id,
                                session_id: *session_id,
                                fallback_title: tab.title.clone(),
                            },
                        ),
                    ));
            }

            // 5. Chrome-like Tab & Group Operations
            pop_body = pop_body.child(Divider::horizontal(ct));
            if !tab.is_plugin_view {
                pop_body = pop_body.child(menu_row(
                    "tabs-ctx-duplicate",
                    IconName::Copy.asset_path(),
                    view.msg(TabsKey::MenuDuplicate),
                    false,
                    ct,
                    dispatch_msg(sink, TabsMessage::DuplicateTab(*tab_id)),
                ));
                if view.tabs.len() > 1 {
                    pop_body = pop_body.child(menu_row(
                        "tabs-ctx-detach",
                        IconName::ExternalLink.asset_path(),
                        view.msg(TabsKey::MenuDetachWindow),
                        false,
                        ct,
                        dispatch_msg(sink, TabsMessage::DetachTabToNewWindow(*tab_id)),
                    ));
                }
                if let Some(hub) = view.services.get::<Arc<dyn WorkspaceHub>>() {
                    for win in hub.list_windows() {
                        if win.window_id == view.window_id {
                            continue;
                        }
                        let target_window_id = win.window_id;
                        let title = if win.title.trim().is_empty() {
                            format!("Window {}", target_window_id.as_u64())
                        } else {
                            win.title
                        };
                        pop_body = pop_body.child(menu_row(
                            ElementId::from(("tabs-ctx-move-win", target_window_id.as_u64())),
                            IconName::ExternalLink.asset_path(),
                            view.fmt(TabsKey::menu_move_to_window(&title)),
                            false,
                            ct,
                            dispatch_msg(
                                sink,
                                TabsMessage::MoveTabToWindow {
                                    tab_id: *tab_id,
                                    target_window_id,
                                },
                            ),
                        ));
                    }
                }
            }
            pop_body = pop_body.child(menu_row(
                "tabs-ctx-reopen-closed",
                IconName::RotateCcw.asset_path(),
                view.msg(TabsKey::MenuReopenClosed),
                false,
                ct,
                dispatch_msg(sink, TabsMessage::ReopenClosedTab),
            ));

            pop_body = pop_body.child(menu_row(
                "tabs-ctx-new-group",
                IconName::FolderPlus.asset_path(),
                view.msg(TabsKey::MenuNewGroup),
                false,
                ct,
                dispatch_msg(sink, TabsMessage::CreateGroupWithTab(*tab_id)),
            ));

            // Quick assign to existing groups
            if !state.groups.is_empty() {
                let mut grp_pills = div()
                    .px(ui_rem(8.0))
                    .py(ui_rem(2.0))
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap(ui_rem(4.0));
                for g in &state.groups {
                    let gid = g.id;
                    let is_member = current_group_id == Some(gid);
                    let gcolor =
                        resolve_color_tag(Some(g.color.as_str()), theme).unwrap_or(theme.accent);
                    let assign_sink = Rc::clone(sink);
                    let tid = *tab_id;
                    let label: SharedString = if g.name.trim().is_empty() {
                        view.fmt(TabsKey::group_default_name(gid))
                    } else {
                        SharedString::from(g.name.clone())
                    };
                    let rest_bg = gcolor.alpha(if is_member { 0.30 } else { 0.14 });
                    let hover_bg = gcolor.alpha(0.32);
                    let border_col = gcolor.alpha(if is_member { 0.85 } else { 0.40 });
                    let text_col = ct.text;
                    let motion = view.effective_motion();
                    grp_pills = grp_pills.child(with_hover_motion(
                        ("tabs-ctx-join-grp-hover", gid),
                        true,
                        &motion,
                        move |hover_t| {
                            div()
                                .id(("tabs-ctx-join-grp", gid))
                                .px(ui_rem(7.0))
                                .py(ui_rem(2.5))
                                .rounded_full()
                                .bg(lerp_hsla(rest_bg, hover_bg, hover_t))
                                .border_1()
                                .border_color(border_col)
                                .flex()
                                .items_center()
                                .gap(ui_rem(4.0))
                                .cursor_pointer()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(move |_, window, cx| {
                                    assign_sink(
                                        ACTIONS.message(TabsMessage::AssignTabToGroup {
                                            tab_id: tid,
                                            group_id: gid,
                                        }),
                                        window,
                                        cx,
                                    );
                                })
                                .child(
                                    div()
                                        .w(ui_rem(6.0))
                                        .h(ui_rem(6.0))
                                        .rounded_full()
                                        .bg(gcolor),
                                )
                                .child(
                                    div()
                                        .max_w(ui_rem(84.0))
                                        .min_w(ui_rem(0.0))
                                        .text_size(ui_rem(10.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(text_col)
                                        .whitespace_nowrap()
                                        .truncate()
                                        .child(label),
                                )
                        },
                    ));
                }
                pop_body = pop_body.child(grp_pills);
            }

            if current_group_id.is_some() {
                pop_body = pop_body.child(menu_row(
                    "tabs-ctx-ungroup",
                    IconName::ChevronLeft.asset_path(),
                    view.msg(TabsKey::MenuRemoveFromGroup),
                    false,
                    ct,
                    dispatch_msg(sink, TabsMessage::RemoveTabFromGroup(*tab_id)),
                ));
            }

            // 6. Close actions
            let can_close_others = !state
                .close_other_tabs(*tab_id, &state.known_tab_order)
                .is_empty();
            let can_close_right = !state
                .close_tabs_to_right(*tab_id, &state.known_tab_order)
                .is_empty();
            pop_body = pop_body.child(Divider::horizontal(ct));

            let close_sink = Rc::clone(sink);
            let close_tid = *tab_id;
            pop_body = pop_body.child(menu_row(
                "tabs-ctx-close",
                IconName::Close.asset_path(),
                view.msg(TabsKey::MenuClose),
                true,
                ct,
                move |window, cx| {
                    close_sink(ACTIONS.message(TabsMessage::DismissContextMenu), window, cx);
                    close_sink(HostAction::CloseTab(close_tid), window, cx);
                },
            ));

            if can_close_others {
                pop_body = pop_body.child(menu_row(
                    "tabs-ctx-close-others",
                    IconName::Trash.asset_path(),
                    view.msg(TabsKey::MenuCloseOthers),
                    true,
                    ct,
                    dispatch_msg(sink, TabsMessage::CloseOtherTabs(*tab_id)),
                ));
            }
            if can_close_right {
                pop_body = pop_body.child(menu_row(
                    "tabs-ctx-close-right",
                    IconName::ChevronRight.asset_path(),
                    view.msg(TabsKey::MenuCloseRight),
                    true,
                    ct,
                    dispatch_msg(sink, TabsMessage::CloseTabsToRight(*tab_id)),
                ));
            }

            pop = pop.child(pop_body.smooth_scroll());

            Some(
                div()
                    .absolute()
                    .top(rect.top)
                    .left(rect.left)
                    .occlude()
                    .cursor_default()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .on_scroll(|_, _, cx| cx.stop_propagation())
                    .child(pop)
                    .into_any_element(),
            )
        }
        ContextMenuState::Group {
            group_id,
            anchor_x,
            anchor_y,
        } => {
            let group = state.group_by_id(*group_id)?;
            let rect = compute_context_menu_rect(
                vp,
                chrome,
                *anchor_x,
                *anchor_y,
                GROUP_MENU_EST_HEIGHT_PX,
            );

            let pop_body = div()
                .id("tabs-group-menu-scroll")
                .w_full()
                .min_h(ui_rem(0.0))
                .max_h(rect.scroll_max_height)
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .child(menu_row(
                    "tabs-gctx-rename",
                    IconName::Edit.asset_path(),
                    view.msg(TabsKey::GroupRename),
                    false,
                    ct,
                    dispatch_msg(sink, TabsMessage::OpenRenameGroup(*group_id)),
                ))
                .child(menu_row(
                    "tabs-gctx-collapse",
                    if group.collapsed {
                        IconName::ChevronDown.asset_path()
                    } else {
                        IconName::ChevronUp.asset_path()
                    },
                    if group.collapsed {
                        view.msg(TabsKey::GroupExpand)
                    } else {
                        view.msg(TabsKey::GroupCollapse)
                    },
                    false,
                    ct,
                    dispatch_msg(sink, TabsMessage::ToggleGroupCollapsed(*group_id)),
                ))
                .child(Divider::horizontal(ct))
                .child(render_color_picker_row(
                    view.msg(TabsKey::GroupColor),
                    Some(group.color.as_str()),
                    false,
                    view,
                    sink,
                    {
                        let gid = *group_id;
                        move |color| TabsMessage::SetGroupColor {
                            group_id: gid,
                            color: color.unwrap_or_else(|| "#3B82F6".to_string()),
                        }
                    },
                    Some(TabsMessage::OpenCustomGroupColor(*group_id)),
                ))
                .child(Divider::horizontal(ct))
                .child(menu_row(
                    "tabs-gctx-ungroup",
                    IconName::FolderPlus.asset_path(),
                    view.msg(TabsKey::GroupUngroupAll),
                    false,
                    ct,
                    dispatch_msg(sink, TabsMessage::UngroupAll(*group_id)),
                ))
                .child(menu_row(
                    "tabs-gctx-close",
                    IconName::Trash.asset_path(),
                    view.msg(TabsKey::GroupCloseGroup),
                    true,
                    ct,
                    dispatch_msg(sink, TabsMessage::CloseGroup(*group_id)),
                ));

            let pop = Popover::new("tabs-group-menu-popover", ct)
                .edge(if bar_bottom {
                    PopoverEdge::Bottom
                } else {
                    PopoverEdge::Top
                })
                .width(rect.width_design())
                .max_height(rect.max_height_design())
                .padding(6.0)
                .motion(motion)
                .child(pop_body.smooth_scroll());

            Some(
                div()
                    .absolute()
                    .top(rect.top)
                    .left(rect.left)
                    .occlude()
                    .cursor_default()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .on_scroll(|_, _, cx| cx.stop_propagation())
                    .child(pop)
                    .into_any_element(),
            )
        }
    }
}

/// Renders the Z5 Rename / Custom Hex Color modal dialog.
pub fn render_rename_modal(
    dialog: &RenameDialogState,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let motion = view.effective_motion();

    let (title_key, placeholder_key, icon) = match dialog.target {
        RenameTarget::Tab(_) => (
            TabsKey::RenameTabTitle,
            TabsKey::RenamePlaceholder,
            IconName::Edit,
        ),
        RenameTarget::Group(_) => (
            TabsKey::RenameGroupTitle,
            TabsKey::RenamePlaceholder,
            IconName::FolderPlus,
        ),
        RenameTarget::TabCustomColor(_) | RenameTarget::GroupCustomColor(_) => (
            TabsKey::RenameCustomHexTitle,
            TabsKey::RenameCustomHexPlaceholder,
            IconName::Palette,
        ),
    };

    let sel_sink = Rc::clone(sink);
    let input = TextInput::new(
        "tabs-rename-modal-input",
        dialog.input.text().to_string(),
        ct,
    )
    .selection(dialog.input.selection_anchor(), dialog.input.cursor())
    .placeholder(view.msg(placeholder_key))
    .focused(true)
    .motion(motion)
    .on_selection_change(move |anchor, cursor, window, cx| {
        sel_sink(
            ACTIONS.message(TabsMessage::SetRenameSelection { anchor, cursor }),
            window,
            cx,
        );
    });

    let mut footer = div().flex().flex_wrap().items_center().gap(px(8.0));
    if matches!(dialog.target, RenameTarget::Tab(_)) && dialog.has_custom_title {
        footer = footer.child(
            Button::new("tabs-rename-reset", view.msg(TabsKey::RenameReset), ct)
                .variant(ButtonVariant::Ghost)
                .size(ControlSize::Sm)
                .icon(IconName::RotateCcw)
                .motion(motion)
                .on_click(dispatch_msg(sink, TabsMessage::ResetRenameTabTitle)),
        );
    }
    footer = footer
        .child(
            Button::new("tabs-rename-cancel", view.msg(TabsKey::RenameCancel), ct)
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Sm)
                .motion(motion)
                .on_click(dispatch_msg(sink, TabsMessage::CancelRenameModal)),
        )
        .child(
            Button::new("tabs-rename-save", view.msg(TabsKey::RenameSave), ct)
                .variant(ButtonVariant::Primary)
                .size(ControlSize::Sm)
                .icon(IconName::Check)
                .motion(motion)
                .on_click(dispatch_msg(sink, TabsMessage::CommitRenameModal)),
        );

    let mut body = div().flex().flex_col().gap(px(10.0)).child(input);

    // Live color swatch preview when editing a custom hex color
    if matches!(
        dialog.target,
        RenameTarget::TabCustomColor(_) | RenameTarget::GroupCustomColor(_)
    ) {
        let parsed = parse_hex_color(dialog.input.text().trim()).ok();
        let preview_color = parsed.map_or(ct.border_subtle, |rgb| rgb_to_hsla(rgb, 1.0));
        body = body.child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .w(ui_rem(20.0))
                        .h(ui_rem(20.0))
                        .rounded(px(5.0))
                        .bg(preview_color)
                        .border_1()
                        .border_color(ct.border_overlay),
                )
                .child(
                    div()
                        .text_size(ui_rem(11.5))
                        .text_color(ct.text_muted)
                        .child(parsed.map_or_else(|| "#RRGGBB".to_string(), format_hex_color)),
                ),
        );
    }

    Modal::new("tabs-rename-modal", ct)
        .width(400.0)
        .max_height(360.0)
        .scrollable(true)
        .title(view.msg(title_key))
        .icon(icon)
        .close_icon(IconName::Close)
        .motion(motion)
        .on_dismiss(dispatch_msg(sink, TabsMessage::CancelRenameModal))
        .footer(footer)
        .child(body)
        .into_any_element()
}

/// Renders the Z5 Session Watermark configurator modal.
pub fn render_watermark_modal(
    dialog: &WatermarkDialogState,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();

    let text_focus_sink = Rc::clone(sink);
    let text_sel_sink = Rc::clone(sink);
    let text_input = TextInput::new(
        "tabs-wm-text-input",
        dialog.text_input.text().to_string(),
        ct,
    )
    .selection(
        dialog.text_input.selection_anchor(),
        dialog.text_input.cursor(),
    )
    .placeholder(view.msg(TabsKey::WatermarkTextPlaceholder))
    .focused(dialog.focused_field == WatermarkField::Text)
    .motion(motion)
    .on_focus(move |window, cx| {
        text_focus_sink(
            ACTIONS.message(TabsMessage::FocusWatermarkField(WatermarkField::Text)),
            window,
            cx,
        );
    })
    .on_selection_change(move |anchor, cursor, window, cx| {
        text_sel_sink(
            ACTIONS.message(TabsMessage::SetWatermarkSelection {
                field: WatermarkField::Text,
                anchor,
                cursor,
            }),
            window,
            cx,
        );
    });

    let hex_focus_sink = Rc::clone(sink);
    let hex_sel_sink = Rc::clone(sink);
    let hex_input = TextInput::new(
        "tabs-wm-color-hex-input",
        dialog.color_hex_input.text().to_string(),
        ct,
    )
    .selection(
        dialog.color_hex_input.selection_anchor(),
        dialog.color_hex_input.cursor(),
    )
    .placeholder(view.msg(TabsKey::RenameCustomHexPlaceholder))
    .focused(dialog.focused_field == WatermarkField::ColorHex)
    .motion(motion)
    .on_focus(move |window, cx| {
        hex_focus_sink(
            ACTIONS.message(TabsMessage::FocusWatermarkField(WatermarkField::ColorHex)),
            window,
            cx,
        );
    })
    .on_selection_change(move |anchor, cursor, window, cx| {
        hex_sel_sink(
            ACTIONS.message(TabsMessage::SetWatermarkSelection {
                field: WatermarkField::ColorHex,
                anchor,
                cursor,
            }),
            window,
            cx,
        );
    });

    // Opacity slider + presets
    let op_norm = (dialog.opacity / SessionWatermark::MAX_OPACITY).clamp(0.0, 1.0);
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "watermark dialog opacity is clamped to a small non-negative percentage"
    )]
    let op_pct_val = (dialog.opacity * 100.0).round() as u32;
    let op_pct = format!("{op_pct_val}%");
    let op_slider_sink = Rc::clone(sink);
    let op_pick: SliderPickHandler = Rc::new(move |t, window, cx| {
        let opacity = t.clamp(0.0, 1.0) * SessionWatermark::MAX_OPACITY;
        op_slider_sink(
            ACTIONS.message(TabsMessage::SetWatermarkModalOpacity(opacity)),
            window,
            cx,
        );
    });

    let op_preset_idx = nearest_index(&WATERMARK_OPACITY_PRESETS, dialog.opacity);
    let op_preset_sink = Rc::clone(sink);
    let op_presets = SegmentedControl::new(
        "tabs-wm-op-presets",
        vec![
            SegmentedItem::new(view.msg(TabsKey::WatermarkOpacitySubtle)),
            SegmentedItem::new(view.msg(TabsKey::WatermarkOpacityDefault)),
            SegmentedItem::new(view.msg(TabsKey::WatermarkOpacityClear)),
            SegmentedItem::new(view.msg(TabsKey::WatermarkOpacityBold)),
        ],
        op_preset_idx,
        ct,
    )
    .size(ControlSize::Xs)
    .pill_style(SegmentedPillStyle::Elevated)
    .motion(motion)
    .on_change(move |idx, window, cx| {
        if let Some(&op) = WATERMARK_OPACITY_PRESETS.get(idx) {
            op_preset_sink(
                ACTIONS.message(TabsMessage::SetWatermarkModalOpacity(op)),
                window,
                cx,
            );
        }
    });

    // Font scale segmented selector
    let scale_idx = nearest_index(&WATERMARK_SCALE_PRESETS, dialog.font_scale);
    let scale_sink = Rc::clone(sink);
    let scale_seg = SegmentedControl::new(
        "tabs-wm-scale-seg",
        vec![
            SegmentedItem::new("0.75×"),
            SegmentedItem::new("1.0×"),
            SegmentedItem::new("1.4×"),
            SegmentedItem::new("1.8×"),
        ],
        scale_idx,
        ct,
    )
    .size(ControlSize::Xs)
    .pill_style(SegmentedPillStyle::Elevated)
    .motion(motion)
    .on_change(move |idx, window, cx| {
        if let Some(&scale) = WATERMARK_SCALE_PRESETS.get(idx) {
            scale_sink(
                ACTIONS.message(TabsMessage::SetWatermarkModalScale(scale)),
                window,
                cx,
            );
        }
    });

    // Live terminal preview strip
    let wm_preview = dialog.to_watermark();
    let preview_fg = wm_preview.color.map_or_else(
        || {
            theme
                .term_fg
                .alpha((wm_preview.opacity * 2.2).clamp(0.06, 0.65))
        },
        |rgb| rgb_to_hsla(rgb, (wm_preview.opacity * 2.4).clamp(0.08, 0.72)),
    );
    let preview_label = if !wm_preview.enabled {
        "—".to_string()
    } else if wm_preview.text.is_empty() {
        "WATERMARK".to_string()
    } else {
        wm_preview.text.clone()
    };

    let preview_box = div()
        .w_full()
        .h(ui_rem(64.0))
        .rounded(px(ct.radius_sm))
        .bg(theme.term_bg)
        .border_1()
        .border_color(ct.border_subtle)
        .overflow_hidden()
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .text_size(ui_rem((20.0 * wm_preview.font_scale).clamp(14.0, 36.0)))
                .font_weight(FontWeight::BOLD)
                .text_color(preview_fg)
                .truncate()
                .child(preview_label),
        );

    let footer = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(
            Button::new(
                "tabs-wm-clear-override",
                view.msg(TabsKey::WatermarkClearOverride),
                ct,
            )
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Sm)
            .icon(IconName::RotateCcw)
            .motion(motion)
            .on_click(dispatch_msg(sink, TabsMessage::ClearWatermarkOverride)),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(
                    Button::new("tabs-wm-cancel", view.msg(TabsKey::RenameCancel), ct)
                        .variant(ButtonVariant::Secondary)
                        .size(ControlSize::Sm)
                        .motion(motion)
                        .on_click(dispatch_msg(sink, TabsMessage::CancelWatermarkModal)),
                )
                .child(
                    Button::new("tabs-wm-save", view.msg(TabsKey::RenameSave), ct)
                        .variant(ButtonVariant::Primary)
                        .size(ControlSize::Sm)
                        .icon(IconName::Check)
                        .motion(motion)
                        .on_click(dispatch_msg(sink, TabsMessage::CommitWatermarkModal)),
                ),
        );

    Modal::new("tabs-watermark-modal", ct)
        .width(460.0)
        .max_height(600.0)
        .scrollable(true)
        .title(view.msg(TabsKey::WatermarkModalTitle))
        .icon(IconName::Stamp)
        .close_icon(IconName::Close)
        .motion(motion)
        .on_dismiss(dispatch_msg(sink, TabsMessage::CancelWatermarkModal))
        .footer(footer)
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(12.0))
                .child(
                    ToggleRow::new(
                        "tabs-wm-enabled-toggle",
                        view.msg(TabsKey::WatermarkEnabledLabel),
                        dialog.enabled,
                        ct,
                    )
                    .motion(motion)
                    .on_toggle(dispatch_msg(
                        sink,
                        TabsMessage::SetWatermarkModalEnabled(!dialog.enabled),
                    )),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .child(SectionHeader::new(
                            view.msg(TabsKey::WatermarkTextLabel),
                            ct,
                        ))
                        .child(text_input),
                )
                .child(render_color_picker_row(
                    view.msg(TabsKey::WatermarkColorLabel),
                    dialog.selected_color.as_deref(),
                    true,
                    view,
                    sink,
                    TabsMessage::SetWatermarkModalColor,
                    None,
                ))
                .child(hex_input)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .child(
                            SectionHeader::new(view.msg(TabsKey::WatermarkOpacityLabel), ct)
                                .trailing(op_pct),
                        )
                        .child(
                            Slider::new("tabs-wm-op-slider", op_norm, ct, op_pick).motion(motion),
                        )
                        .child(op_presets),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .child(SectionHeader::new(
                            view.msg(TabsKey::WatermarkScaleLabel),
                            ct,
                        ))
                        .child(scale_seg),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .child(SectionHeader::new(
                            view.msg(TabsKey::WatermarkPreviewLabel),
                            ct,
                        ))
                        .child(preview_box),
                ),
        )
        .into_any_element()
}

fn menu_row(
    id: impl Into<ElementId>,
    icon_path: &'static str,
    label: impl Into<SharedString>,
    danger: bool,
    ct: &pawsh_ui::ComponentTheme,
    on_click: impl Fn(&mut gpui_kit::Window, &mut gpui_kit::App) + 'static,
) -> AnyElement {
    let id = id.into();
    let label = label.into();
    let fg = if danger { ct.danger } else { ct.text };
    let icon_fg = if danger { ct.danger } else { ct.text_muted };
    let hover_bg = if danger {
        ct.danger.alpha(0.14)
    } else {
        ct.control_hover
    };

    let radius_sm = ct.radius_sm;
    let inner_id = id.clone();
    with_hover_motion_cx(id, true, move |hover_t| {
        div()
            .id(inner_id.clone())
            .w_full()
            .h(ui_rem(28.0))
            .px(ui_rem(8.0))
            .rounded(ui_rem(radius_sm))
            .bg(lerp_hsla(transparent_black(), hover_bg, hover_t))
            .flex()
            .flex_row()
            .items_center()
            .gap(ui_rem(8.0))
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, window, cx| on_click(window, cx))
            .child(render_icon_path(icon_path, ICON_SM, icon_fg))
            .child(
                div()
                    .flex_1()
                    .min_w(ui_rem(0.0))
                    .text_size(ui_rem(12.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(fg)
                    .truncate()
                    .child(label),
            )
    })
    .into_any_element()
}

fn render_color_picker_row(
    title: impl Into<SharedString>,
    active_hex: Option<&str>,
    allow_clear: bool,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
    make_msg: impl Fn(Option<String>) -> TabsMessage,
    custom_hex_msg: Option<TabsMessage>,
) -> AnyElement {
    let title = title.into();
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();

    let mut swatches = div()
        .flex()
        .flex_row()
        .items_center()
        .flex_wrap()
        .gap(ui_rem(5.0));

    for (idx, preset) in TAB_COLOR_PRESETS.iter().enumerate() {
        let color = resolve_color_tag(Some(preset.hex), theme).unwrap_or(theme.accent);
        let selected = active_hex.is_some_and(|c| {
            c.eq_ignore_ascii_case(preset.hex) || c.eq_ignore_ascii_case(preset.id)
        });
        let msg = make_msg(Some(preset.hex.to_string()));
        let click_sink = Rc::clone(sink);
        let tip = view.msg(preset.message_key());
        swatches = swatches.child(
            div()
                .id(("tabs-color-swatch", idx))
                .w(ui_rem(18.0))
                .h(ui_rem(18.0))
                .rounded_full()
                .bg(color)
                .border_2()
                .border_color(if selected {
                    ct.text
                } else {
                    transparent_black()
                })
                .cursor_pointer()
                .tooltip(TooltipView::for_text(tip, ct, motion))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, window, cx| {
                    click_sink(ACTIONS.message(msg.clone()), window, cx);
                }),
        );
    }

    if allow_clear {
        let clear_msg = make_msg(None);
        let clear_sink = Rc::clone(sink);
        let hover_bg = ct.control_hover;
        let rest_bg = ct.pill_bg;
        let border_col = if active_hex.is_none() {
            ct.accent
        } else {
            ct.border_subtle
        };
        let icon_fg = ct.text_muted;
        let tip = view.msg(TabsKey::MenuClearColor);
        let comp_copy = *ct;
        swatches = swatches.child(with_hover_motion(
            "tabs-color-swatch-clear-hover",
            true,
            &motion,
            move |hover_t| {
                div()
                    .id("tabs-color-swatch-clear")
                    .w(ui_rem(18.0))
                    .h(ui_rem(18.0))
                    .rounded_full()
                    .bg(lerp_hsla(rest_bg, hover_bg, hover_t))
                    .border_1()
                    .border_color(border_col)
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .tooltip(TooltipView::for_text(tip, &comp_copy, motion))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, window, cx| {
                        clear_sink(ACTIONS.message(clear_msg.clone()), window, cx);
                    })
                    .child(render_icon(IconName::Close, 10.0, icon_fg))
            },
        ));
    }

    if let Some(custom_msg) = custom_hex_msg {
        let custom_sink = Rc::clone(sink);
        let hover_bg = ct.control_hover;
        let rest_bg = ct.pill_bg;
        let border_col = ct.border_subtle;
        let text_fg = ct.text_muted;
        let tip = view.msg(TabsKey::MenuCustomColor);
        let comp_copy = *ct;
        swatches = swatches.child(with_hover_motion(
            "tabs-color-swatch-custom-hover",
            true,
            &motion,
            move |hover_t| {
                div()
                    .id("tabs-color-swatch-custom")
                    .h(ui_rem(18.0))
                    .px(ui_rem(5.0))
                    .rounded_full()
                    .bg(lerp_hsla(rest_bg, hover_bg, hover_t))
                    .border_1()
                    .border_color(border_col)
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .tooltip(TooltipView::for_text(tip, &comp_copy, motion))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, window, cx| {
                        custom_sink(ACTIONS.message(custom_msg.clone()), window, cx);
                    })
                    .child(
                        div()
                            .text_size(ui_rem(10.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(text_fg)
                            .child("#"),
                    )
            },
        ));
    }

    div()
        .px(ui_rem(8.0))
        .py(ui_rem(4.0))
        .flex()
        .flex_col()
        .gap(ui_rem(5.0))
        .child(
            div()
                .text_size(ui_rem(10.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(ct.text_muted)
                .child(title),
        )
        .child(swatches)
        .into_any_element()
}

fn nearest_index(presets: &[f32], value: f32) -> usize {
    presets
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| (*a - value).abs().total_cmp(&(*b - value).abs()))
        .map_or(1, |(idx, _)| idx)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_ui::UiScale;

    #[test]
    fn context_menu_clears_scaled_and_compact_chrome_bars_in_normal_and_swapped_layouts() {
        let vp_2x = ViewportScaleMetrics::new(size(px(1280.0), px(720.0)), UiScale::new(2.0));

        // Normal comfortable layout at 2.0x: titlebar=38*2=76, statusbar=26*2=52
        let normal = ChromeLayoutState::default();
        let tab_top = compute_context_menu_rect(vp_2x, normal, 100.0, 10.0, TAB_MENU_EST_HEIGHT_PX);
        assert_eq!(f32::from(tab_top.top), 38.0 * 2.0 + CONTEXT_MENU_EDGE_MARGIN_PX);

        let grp_bottom =
            compute_context_menu_rect(vp_2x, normal, 100.0, 700.0, GROUP_MENU_EST_HEIGHT_PX);
        let expected_bottom_pad = 26.0 * 2.0 + CONTEXT_MENU_EDGE_MARGIN_PX;
        assert!(
            f32::from(grp_bottom.top) + GROUP_MENU_EST_HEIGHT_PX * 2.0
                <= 720.0 - expected_bottom_pad + 0.01
        );

        // Compact layout at 1.5x: titlebar=30*1.5=45, statusbar=22*1.5=33
        let compact = ChromeLayoutState {
            compact_bars: true,
            ..ChromeLayoutState::default()
        };
        let vp_15 = ViewportScaleMetrics::new(size(px(1280.0), px(720.0)), UiScale::new(1.5));
        let compact_top =
            compute_context_menu_rect(vp_15, compact, 50.0, 0.0, GROUP_MENU_EST_HEIGHT_PX);
        assert_eq!(
            f32::from(compact_top.top),
            30.0 * 1.5 + CONTEXT_MENU_EDGE_MARGIN_PX
        );

        // Swapped compact Quake layout (status bar on top=22, tab bar on bottom=30) at 2.0x
        let swapped = ChromeLayoutState {
            quake_active: true,
            swap_bars: true,
            compact_bars: true,
            ..ChromeLayoutState::default()
        };
        let swapped_top =
            compute_context_menu_rect(vp_2x, swapped, 50.0, 0.0, GROUP_MENU_EST_HEIGHT_PX);
        assert_eq!(
            f32::from(swapped_top.top),
            22.0 * 2.0 + CONTEXT_MENU_EDGE_MARGIN_PX
        );
        let swapped_bottom =
            compute_context_menu_rect(vp_2x, swapped, 50.0, 720.0, GROUP_MENU_EST_HEIGHT_PX);
        let expected_swapped_bottom_pad = 30.0 * 2.0 + CONTEXT_MENU_EDGE_MARGIN_PX;
        assert!(
            f32::from(swapped_bottom.top) + GROUP_MENU_EST_HEIGHT_PX * 2.0
                <= 720.0 - expected_swapped_bottom_pad + 0.01
        );
    }
}
