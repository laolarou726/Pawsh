//! Raycast / Linear-style 560px frosted Command Palette & Quick Connect modal and
//! Titlebar Search button renderer.
//!
//! Zero compile-time coupling to any transport plugin (`pawsh.ssh`, etc.): renders any
//! active [`pawsh_plugin_api::QuickConnectEntry`] alongside all active commands in
//! [`pawsh_plugin_api::CommandRegistry`].

use crate::i18n::{PaletteCmdKey, PaletteKey};
use crate::search::{
    PaletteItem, PaletteSection, build_palette_items_with_snippets, has_direct_target,
    lookup_command_category, lookup_command_title, resolve_snippet_provider,
};
use crate::{
    CMD_TOGGLE_PALETTE, MAX_PINNED_COMMANDS, OVERLAY_ID, PLUGIN_ID, PaletteMsg, is_command_pinnable,
};
use gpui_kit::{
    AnimationExt, AnyElement, Div, InteractiveElement, IntoElement, ListSizingBehavior,
    MouseButton, ParentElement, ScrollStrategy, SharedString, Styled, div, point, px,
};
use pawsh_core::I18nSnapshot;
use pawsh_plugin_api::{
    CommandId, CommandSpec, HostAction, PluginActions, QuickConnectEntry, SnippetSummary,
};
use pawsh_ui::components::{
    Badge, ButtonVariant, ControlSize, Divider, EmptyState, Icon, IconButton, IconSource, ListRow,
    SearchInput, SectionHeader, TextEditState, Tone, VirtualList, VirtualScrollHandle,
};
use pawsh_ui::motion::{MotionPolicy, PrepaintMotionElement};
use pawsh_ui::ui_rem;
use pawsh_ui::{
    AcrylicBackdrop, AcrylicSurfaceKind, HostActionSink, I18nUiExt, ICON_SM, ICON_TOOLBAR,
    IconName, LocalizedTextExt, ResolvedTheme, WhenExt, WorkspaceRenderView, resolve_color_tag,
};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

const ACTIONS: PluginActions = PluginActions::new(PLUGIN_ID);

fn resolve_command_icon(spec: &CommandSpec) -> IconSource {
    if let Some(ref p) = spec.icon_path {
        return IconSource::from(p.clone());
    }
    if let Some(plugin_icon) = IconName::for_plugin(spec.owner.as_str()) {
        return IconSource::from(plugin_icon);
    }
    IconSource::from(IconName::Command)
}

/// Renders pinned Command Palette command buttons for `TitlebarSlot::Right`, skipping any
/// command whose owning plugin is currently disabled (without removing it from persisted config).
///
/// When at least one button renders, appends a subtle vertical divider to separate pinned actions
/// from the Command Palette search trigger.
pub fn render_titlebar_pinned_commands(
    pinned_commands: &[String],
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> Vec<AnyElement> {
    if pinned_commands.is_empty() {
        return Vec::new();
    }

    let metrics = view.viewport_metrics();
    let max_visible = if metrics.is_at_least_design_width(840.0) {
        pinned_commands.len()
    } else {
        4
    };

    let policy = view.effective_motion();
    let btn_box = view.chrome_metrics().titlebar_btn_box;
    let i18n = view.i18n.as_ref();
    let mut elements = Vec::new();

    for (idx, raw_id) in pinned_commands.iter().enumerate() {
        let Some(spec) = view.commands.get(&CommandId::from(raw_id.as_str())) else {
            continue;
        };
        if elements.len() >= max_visible {
            break;
        }
        let icon_source = resolve_command_icon(spec);
        let title_text = lookup_command_title(spec, i18n).map_or_else(
            || SharedString::new(spec.title.as_str()),
            LocalizedTextExt::into_shared,
        );
        let tooltip_label =
            i18n.fmt_shared(PaletteKey::tooltip_pinned_command_hint(title_text.as_ref()));
        let cmd_id_run = spec.id.clone();
        let cmd_id_unpin = spec.id.clone();
        let run_sink = sink.clone();
        let unpin_sink = sink.clone();

        let mut btn = IconButton::new(
            ("titlebar-pinned-cmd", idx),
            icon_source,
            &view.theme.components,
        )
        .variant(ButtonVariant::Ghost)
        .box_size(btn_box)
        .icon_size(ICON_TOOLBAR)
        .radius(6.0)
        .motion(policy)
        .on_click(move |window, cx| {
            run_sink(HostAction::invoke_command(cmd_id_run.clone()), window, cx);
        });

        btn = if let Some(hint) = spec.shortcut_hint() {
            btn.tooltip_with_shortcut(tooltip_label, SharedString::new(hint))
        } else {
            btn.tooltip(tooltip_label)
        };

        elements.push(
            div()
                .flex_shrink_0()
                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                    cx.stop_propagation();
                })
                .on_mouse_down(MouseButton::Right, move |_, window, cx| {
                    cx.stop_propagation();
                    unpin_sink(
                        ACTIONS.message(PaletteMsg::UnpinCommand(cmd_id_unpin.clone())),
                        window,
                        cx,
                    );
                })
                .child(btn)
                .into_any_element(),
        );
    }

    if !elements.is_empty() {
        elements.push(
            div()
                .h(ui_rem(14.0))
                .px(ui_rem(2.0))
                .flex()
                .items_center()
                .flex_shrink_0()
                .child(Divider::vertical(&view.theme.components).margin(0.0))
                .into_any_element(),
        );
    }

    elements
}

/// Renders the quiet Search button in `TitlebarSlot::Right` toggling the Command Palette.
pub fn render_titlebar_search_button(
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let is_open = view
        .active_overlay
        .is_some_and(|id| id.as_str() == OVERLAY_ID);
    let policy = view.effective_motion();
    let toggle_sink = sink.clone();
    let title = view.msg(PaletteCmdKey::ToggleTitle);
    let shortcut = view
        .commands
        .get(&CommandId::from(CMD_TOGGLE_PALETTE))
        .and_then(CommandSpec::shortcut_hint);

    let btn_box = view.chrome_metrics().titlebar_btn_box;
    let mut btn = IconButton::new(
        "titlebar-command-palette",
        IconName::Search,
        &view.theme.components,
    )
    .variant(ButtonVariant::Ghost)
    .box_size(btn_box)
    .icon_size(ICON_TOOLBAR)
    .radius(6.0)
    .active(is_open)
    .motion(policy)
    .on_click(move |window, cx| {
        toggle_sink(HostAction::invoke_command(CMD_TOGGLE_PALETTE), window, cx);
    });

    btn = if let Some(hint) = shortcut {
        btn.tooltip_with_shortcut(title, SharedString::new(hint))
    } else {
        btn.tooltip(title)
    };

    // Stop mouse-down propagation so clicking never triggers titlebar window drag.
    div()
        .flex_shrink_0()
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .child(btn)
        .into_any_element()
}

/// Renders the full-window scrim and motion-aware centered 560px Command Palette modal.
pub fn render_command_palette_modal(
    query: &str,
    selected: usize,
    input_focused: bool,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let query_state = TextEditState::new(query);
    render_command_palette_modal_with_scroll(
        &query_state,
        selected,
        input_focused,
        None,
        view,
        sink,
    )
}

/// Flattened virtual-list row entry inside the Command Palette results viewport.
#[derive(Clone, Debug)]
pub(crate) enum PaletteVirtualRow {
    Header {
        section: PaletteSection,
        is_first: bool,
    },
    Item(usize),
}

/// Pre-computed flattened palette items and per-row heights shared across scroll frames
/// in O(1) via `Rc` so scrolling performs zero fuzzy scoring or sorting.
#[derive(Clone, Debug)]
pub(crate) struct PaletteVirtualLayout {
    pub(crate) items: Rc<[PaletteItem]>,
    pub(crate) rows: Rc<[PaletteVirtualRow]>,
    pub(crate) row_heights: Rc<[f32]>,
    pub(crate) item_to_row: Rc<[usize]>,
}

impl PaletteVirtualLayout {
    pub(crate) fn from_items(items: Vec<PaletteItem>) -> Self {
        let mut rows = Vec::with_capacity(items.len() + 4);
        let mut heights = Vec::with_capacity(items.len() + 4);
        let mut item_to_row = Vec::with_capacity(items.len());
        let mut last_section: Option<PaletteSection> = None;

        for (idx, item) in items.iter().enumerate() {
            let section = item.section();
            if last_section != Some(section) {
                last_section = Some(section);
                let is_first = idx == 0;
                rows.push(PaletteVirtualRow::Header { section, is_first });
                heights.push(if is_first { 25.0 } else { 31.0 });
            }
            item_to_row.push(rows.len());
            rows.push(PaletteVirtualRow::Item(idx));
            let row_h = match item {
                PaletteItem::QuickConnect(entry)
                    if !entry.subtitle.is_empty() && entry.subtitle != entry.title =>
                {
                    44.0
                }
                PaletteItem::Snippet(_) => 44.0,
                _ => 32.0,
            };
            heights.push(row_h);
        }

        Self {
            items: Rc::from(items),
            rows: Rc::from(rows),
            row_heights: Rc::from(heights),
            item_to_row: Rc::from(item_to_row),
        }
    }
}

/// Renders the full-window scrim and motion-aware responsive Command Palette modal with
/// keyboard selection scroll tracking.
pub fn render_command_palette_modal_with_scroll(
    query_state: &TextEditState,
    selected: usize,
    input_focused: bool,
    scroll: Option<(&VirtualScrollHandle, &Cell<bool>)>,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    render_command_palette_modal_with_pinned(
        query_state,
        selected,
        input_focused,
        &[],
        scroll,
        view,
        sink,
    )
}

/// Renders the full-window scrim and motion-aware responsive Command Palette modal with
/// pinned top-bar command state and keyboard selection scroll tracking.
pub fn render_command_palette_modal_with_pinned(
    query_state: &TextEditState,
    selected: usize,
    input_focused: bool,
    pinned_commands: &[String],
    scroll: Option<(&VirtualScrollHandle, &Cell<bool>)>,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let trimmed = query_state.text().trim();
    let snippet_provider = resolve_snippet_provider(view.services);
    let items = build_palette_items_with_snippets(
        trimmed,
        view.commands,
        view.quick_connect,
        snippet_provider.as_deref(),
        Some(view.i18n.as_ref()),
    );
    let layout = PaletteVirtualLayout::from_items(items);
    render_command_palette_modal_cached(
        query_state,
        &layout,
        selected,
        input_focused,
        pinned_commands,
        scroll,
        view,
        sink,
    )
}

#[allow(
    clippy::too_many_arguments,
    reason = "cached command palette modal renderer accepts query, precomputed layout, selection, pinned list, scroll handle, view, and sink"
)]
pub(crate) fn render_command_palette_modal_cached(
    query_state: &TextEditState,
    layout: &PaletteVirtualLayout,
    selected: usize,
    input_focused: bool,
    pinned_commands: &[String],
    scroll: Option<(&VirtualScrollHandle, &Cell<bool>)>,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme;
    let components = &theme.components;
    let policy = view.effective_motion();
    let i18n = view.i18n.as_ref();
    let query = query_state.text();
    let trimmed = query.trim();
    let has_providers = !view.quick_connect.is_empty();
    let split_enabled = view.is_plugin_active("pawsh.split_panes");
    let items: &[PaletteItem] = &layout.items;
    let selected_idx = if items.is_empty() {
        0
    } else {
        selected.min(items.len() - 1)
    };

    let metrics = view.viewport_metrics();
    let card_w = metrics.clamp_width_px(560.0, 300.0, 560.0, 32.0);
    let top_pad_px = if metrics.has_valid_height() {
        (metrics.viewport_height_px() * 0.12).clamp(24.0, metrics.scale.to_px_f32(84.0))
    } else {
        metrics.scale.to_px_f32(84.0)
    };
    let bottom_pad_px = 16.0;
    let card_max_h = metrics
        .has_valid_height()
        .then(|| px((metrics.viewport_height_px() - top_pad_px - bottom_pad_px).max(120.0)));
    let results_max_h = metrics.clamp_height_px(
        340.0,
        metrics.scale.to_px_f32(64.0),
        340.0,
        56.0 + 30.0 + 8.0,
        top_pad_px + bottom_pad_px,
    );

    let leading_icon = if trimmed.starts_with('>') {
        IconName::Command
    } else if has_direct_target(trimmed, view.quick_connect) {
        IconName::Zap
    } else {
        IconName::Search
    };

    let placeholder = if has_providers {
        view.msg(PaletteKey::PlaceholderWithProviders)
    } else {
        view.msg(PaletteKey::PlaceholderCommandsOnly)
    };

    let empty_title = view.msg(PaletteKey::EmptyTitle);
    let empty_hint = has_providers.then(|| view.msg(PaletteKey::EmptyWithProviders));
    let clear_label = view.msg(PaletteKey::TooltipClear);

    let dismiss_sink = sink.clone();
    let dismiss_right_sink = sink.clone();
    let focus_sink = sink.clone();
    let select_sink = sink.clone();
    let clear_sink = sink.clone();

    let mut search_input = SearchInput::new(
        "command-palette-search",
        query.to_string(),
        leading_icon,
        components,
    )
    .state(query_state)
    .placeholder(placeholder)
    .focused(input_focused)
    .size(ControlSize::Lg)
    .clear_icon(IconName::Close)
    .clear_tooltip(clear_label.clone())
    .motion(policy)
    .on_focus(move |window, cx| {
        focus_sink(ACTIONS.message(PaletteMsg::FocusInput), window, cx);
    })
    .on_selection_change(move |anchor, cursor, window, cx| {
        select_sink(
            ACTIONS.message(PaletteMsg::SetSelection { anchor, cursor }),
            window,
            cx,
        );
    })
    .on_clear(move |window, cx| {
        clear_sink(ACTIONS.message(PaletteMsg::ClearQuery), window, cx);
    });

    if !trimmed.is_empty() {
        search_input = search_input.result_count(items.len().to_string());
    }

    // Generous omni-search input header
    let input_row = div()
        .id("command-palette-input-row")
        .w_full()
        .flex_shrink_0()
        .px(ui_rem(12.0))
        .py(ui_rem(10.0))
        .border_b_1()
        .border_color(components.border_divider)
        .child(search_input);

    // Virtualized scrollable results list grouped by section
    let selected_row_ix = layout.item_to_row.get(selected_idx).copied();
    if let Some((handle, pending)) = scroll
        && pending.replace(false)
    {
        if selected_idx == 0 {
            handle.scroll_to_top();
        } else if let Some(ri) = selected_row_ix {
            handle.scroll_to_item(ri, ScrollStrategy::Nearest);
        }
    }

    let results: AnyElement = if items.is_empty() {
        div()
            .id("command-palette-results")
            .min_h(px(0.0))
            .max_h(results_max_h)
            .w_full()
            .py(ui_rem(6.0))
            .flex()
            .flex_col()
            .child(render_empty_state(
                empty_title,
                empty_hint,
                (!trimmed.is_empty()).then_some(clear_label),
                theme,
                policy,
                sink,
            ))
            .into_any_element()
    } else {
        let rows_rc = Rc::clone(&layout.rows);
        let items_rc = Rc::clone(&layout.items);
        let pinned_rc: Rc<[String]> = Rc::from(pinned_commands);
        let i18n_clone = i18n.clone();
        let theme_arc = Arc::clone(view.theme);
        let sink_rc = Rc::clone(sink);

        VirtualList::variable_item(
            "command-palette-results",
            Rc::clone(&layout.row_heights),
            move |row_idx, _, _| {
                let Some(entry) = rows_rc.get(row_idx) else {
                    return div().into_any_element();
                };
                match entry {
                    PaletteVirtualRow::Header { section, is_first } => render_section_header(
                        i18n_clone.msg_shared(section.key()),
                        *is_first,
                        theme_arc.as_ref(),
                    )
                    .into_any_element(),
                    PaletteVirtualRow::Item(idx) => {
                        let Some(item) = items_rc.get(*idx) else {
                            return div().into_any_element();
                        };
                        render_palette_item(
                            *idx,
                            item,
                            *idx == selected_idx,
                            split_enabled,
                            &pinned_rc,
                            &i18n_clone,
                            theme_arc.as_ref(),
                            policy,
                            &sink_rc,
                        )
                    }
                }
            },
        )
        .row_gap(ui_rem(2.0))
        .sizing_behavior(ListSizingBehavior::Infer)
        .motion(policy)
        .track_scroll_opt(scroll.map(|(h, _)| h))
        .min_h(px(0.0))
        .max_h(results_max_h)
        .w_full()
        .py(ui_rem(6.0))
        .into_any_element()
    };

    let footer_left = if has_providers {
        if split_enabled {
            view.msg(PaletteKey::FooterWithProviders)
        } else {
            view.msg(PaletteKey::FooterWithProvidersNoSplit)
        }
    } else {
        view.msg(PaletteKey::FooterCommandsOnly)
    };

    let mut footer = div()
        .h(ui_rem(30.0))
        .w_full()
        .flex_shrink_0()
        .overflow_hidden()
        .px(ui_rem(14.0))
        .bg(components.control_bg)
        .border_t_1()
        .border_color(components.border_divider)
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(ui_rem(8.0))
        .text_size(ui_rem(11.0))
        .text_color(components.text_muted)
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .whitespace_nowrap()
                .truncate()
                .child(footer_left),
        );

    if metrics.scale.to_design(f32::from(card_w)) >= 380.0 {
        footer = footer.child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_size(ui_rem(10.5))
                .text_color(components.text_muted)
                .child(view.msg(PaletteKey::FooterCommandsPrefix)),
        );
    }

    // Elevated frosted modal card (top-anchored, responsive up to 560px)
    let exiting = view
        .active_overlay
        .is_none_or(|id| id.as_str() != OVERLAY_ID);

    let mut card = div()
        .id("command-palette-card")
        .w(card_w)
        .when_some(card_max_h, Styled::max_h)
        .rounded(ui_rem(components.radius_lg))
        .overflow_hidden()
        .when(!components.acrylic_blur, |d| d.bg(components.modal_bg))
        .border_1()
        .border_color(components.border_overlay)
        .shadow(components.modal_shadow(&policy))
        .relative()
        .flex()
        .flex_col();

    if !exiting {
        card = card
            .occlude()
            .cursor_default()
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .on_mouse_down(MouseButton::Right, |_, _, cx| {
                cx.stop_propagation();
            })
            .on_scroll(|_, _, cx| {
                cx.stop_propagation();
            });
    }

    let card = card
        .child(
            AcrylicBackdrop::new(
                AcrylicSurfaceKind::FloatingModal,
                components.modal_bg,
                components,
            )
            .radius(components.radius_lg),
        )
        .when(!components.acrylic_blur, |d| {
            d.child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(1.0))
                    .bg(components.specular_rim),
            )
        })
        .child(input_row)
        .child(results)
        .child(footer);

    // Zero-reflow top-anchored drop (`dy: -10px -> 0`) + independent scrim opacity fade.
    let (scrim_layer, card_el): (AnyElement, AnyElement) =
        if policy.should_animate_overlay() && !policy.modal_duration.is_zero() {
            let scrim_anim = policy.build_animation(policy.modal_duration, policy.panel_easing);
            let scrim = div()
                .absolute()
                .inset_0()
                .bg(components.scrim)
                .with_animation("command-palette-scrim-enter", scrim_anim, |el, t| {
                    el.opacity(t.clamp(0.0, 1.0))
                })
                .into_any_element();

            let travel_y = if policy.page_slide_motion { -10.0 } else { 0.0 };
            let card_anim = policy.build_animation(policy.modal_duration, policy.modal_easing);
            let animated_card = PrepaintMotionElement::new(card, point(px(0.0), px(0.0)), false)
                .with_animation("command-palette-card-enter", card_anim, move |el, t| {
                    let inv = 1.0 - t;
                    el.with_offset(point(px(0.0), px(travel_y * inv)))
                        .map_element(|inner| inner.opacity(t.clamp(0.0, 1.0)))
                })
                .into_any_element();
            (scrim, animated_card)
        } else {
            (
                div()
                    .absolute()
                    .inset_0()
                    .bg(components.scrim)
                    .into_any_element(),
                card.into_any_element(),
            )
        };

    // Full-window scrim container (top-anchored so result count changes never shift input;
    // click-through while host `PresenceSlot` runs its exit animation).
    let mut scrim = div()
        .id("command-palette-scrim")
        .absolute()
        .inset_0()
        .pt(px(top_pad_px))
        .pb(px(bottom_pad_px))
        .flex()
        .justify_center()
        .items_start();

    if !exiting {
        scrim = scrim
            .occlude()
            .cursor_default()
            .on_scroll(|_, _, cx| {
                cx.stop_propagation();
            })
            .on_mouse_down(MouseButton::Left, move |_ev, window, cx| {
                dismiss_sink(ACTIONS.message(PaletteMsg::Close), window, cx);
            })
            .on_mouse_down(MouseButton::Right, move |_ev, window, cx| {
                dismiss_right_sink(ACTIONS.message(PaletteMsg::Close), window, cx);
            });
    }

    scrim.child(scrim_layer).child(card_el).into_any_element()
}

fn render_empty_state(
    empty_title: SharedString,
    empty_hint: Option<SharedString>,
    clear_label: Option<SharedString>,
    theme: &ResolvedTheme,
    policy: MotionPolicy,
    sink: &HostActionSink,
) -> Div {
    let mut empty = EmptyState::new(empty_title, &theme.components)
        .icon(IconName::Search)
        .motion(policy);
    if let Some(hint) = empty_hint {
        empty = empty.description(hint);
    }
    if let Some(label) = clear_label {
        let clear_sink = sink.clone();
        empty = empty.action(label, move |window, cx| {
            clear_sink(ACTIONS.message(PaletteMsg::ClearQuery), window, cx);
        });
    }
    div().w_full().flex_shrink_0().child(empty)
}

fn render_section_header(label: SharedString, is_first: bool, theme: &ResolvedTheme) -> Div {
    div()
        .w_full()
        .flex_shrink_0()
        .px(ui_rem(14.0))
        .pt(if is_first { ui_rem(4.0) } else { ui_rem(10.0) })
        .pb(ui_rem(3.0))
        .child(SectionHeader::new(label, &theme.components))
}

#[allow(
    clippy::too_many_arguments,
    reason = "palette item renderer threads index, item, selection/split flags, i18n, theme, policy, and sink"
)]
fn render_palette_item(
    idx: usize,
    item: &PaletteItem,
    is_selected: bool,
    split_enabled: bool,
    pinned_commands: &[String],
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    policy: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    match item {
        PaletteItem::QuickConnect(entry) => render_quick_connect_row(
            idx,
            entry,
            is_selected,
            split_enabled,
            i18n,
            theme,
            policy,
            sink,
        )
        .into_any_element(),
        PaletteItem::Snippet(snippet) => {
            render_snippet_row(idx, snippet, is_selected, theme, policy, sink).into_any_element()
        }
        PaletteItem::Command(spec) => render_command_row(
            idx,
            spec,
            is_selected,
            pinned_commands,
            i18n,
            theme,
            policy,
            sink,
        )
        .into_any_element(),
        PaletteItem::OpenLocalTab => {
            render_local_tab_row(idx, is_selected, split_enabled, i18n, theme, policy, sink)
                .into_any_element()
        }
    }
}

fn render_split_action_button(
    idx: usize,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    policy: MotionPolicy,
    on_split: impl Fn(&mut gpui_kit::Window, &mut gpui_kit::App) + 'static,
) -> AnyElement {
    // Stop mouse-down and click propagation so clicking the trailing split icon never triggers
    // the parent `ListRow`'s open-in-tab click handler.
    div()
        .flex_shrink_0()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(
            IconButton::new(
                ("cp-item-split", idx),
                IconName::SplitHorizontal,
                &theme.components,
            )
            .variant(ButtonVariant::Ghost)
            .box_size(22.0)
            .icon_size(ICON_SM)
            .radius(5.0)
            .tooltip_with_shortcut(
                i18n.msg_shared(PaletteKey::TooltipOpenInSplit),
                SharedString::new_static("⇧↵"),
            )
            .motion(policy)
            .on_click(move |window, cx| {
                cx.stop_propagation();
                on_split(window, cx);
            }),
        )
        .into_any_element()
}

fn render_snippet_row(
    idx: usize,
    snippet: &SnippetSummary,
    is_selected: bool,
    theme: &ResolvedTheme,
    policy: MotionPolicy,
    sink: &HostActionSink,
) -> Div {
    let act = sink.clone();
    let snippet_id = snippet.id.clone();
    let auto_execute = snippet.auto_execute;

    let subtitle = if snippet.description.is_empty() {
        snippet.command.clone()
    } else {
        format!("{} · {}", snippet.command, snippet.description)
    };
    let folder_label = snippet
        .folder
        .as_deref()
        .map(str::trim)
        .filter(|f| !f.is_empty());

    let mut row = ListRow::new(("cp-item", idx), snippet.title.clone(), &theme.components)
        .icon(IconName::Code)
        .subtitle(subtitle)
        .selected(is_selected)
        .compact(true)
        .motion(policy)
        .on_click(move |window, cx| {
            act(
                ACTIONS.message(PaletteMsg::ExecuteSnippet {
                    id: snippet_id.clone(),
                    execute: auto_execute,
                }),
                window,
                cx,
            );
        });
    if let Some(folder) = folder_label {
        row = row.trailing(
            div()
                .max_w(ui_rem(130.0))
                .flex_shrink_0()
                .text_size(ui_rem(11.0))
                .text_color(theme.components.text_muted)
                .whitespace_nowrap()
                .truncate()
                .child(SharedString::new(folder)),
        );
    }

    div().w_full().flex_shrink_0().px(ui_rem(8.0)).child(row)
}

#[allow(
    clippy::too_many_arguments,
    reason = "command row renderer threads index, spec, selection, pinned list, i18n, theme, policy, and sink"
)]
fn render_command_row(
    idx: usize,
    spec: &CommandSpec,
    is_selected: bool,
    pinned_commands: &[String],
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    policy: MotionPolicy,
    sink: &HostActionSink,
) -> Div {
    let act = sink.clone();
    let cmd_id = spec.id.clone();
    let icon_source = resolve_command_icon(spec);

    let title_text = lookup_command_title(spec, i18n).map_or_else(
        || SharedString::new(spec.title.as_str()),
        LocalizedTextExt::into_shared,
    );
    let cat_text = lookup_command_category(spec, i18n).map_or_else(
        || SharedString::new(spec.category.as_str()),
        LocalizedTextExt::into_shared,
    );

    let shortcut_hint = spec.shortcut_hint().map(SharedString::new);

    let mut row = ListRow::new(("cp-item", idx), title_text, &theme.components)
        .icon(icon_source)
        .selected(is_selected)
        .compact(true)
        .motion(policy)
        .on_click(move |window, cx| {
            act(
                ACTIONS.message(PaletteMsg::ExecuteCommand(cmd_id.clone())),
                window,
                cx,
            );
        });

    let mut trailing = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(ui_rem(6.0))
        .flex_shrink_0();

    if let Some(hint) = shortcut_hint {
        trailing = trailing.child(
            Badge::new(hint, &theme.components)
                .tone(Tone::Neutral)
                .bordered(true)
                .monospace(true)
                .max_width(140.0)
                .size(ControlSize::Xs),
        );
    } else if !cat_text.is_empty() {
        trailing = trailing.child(
            div()
                .max_w(ui_rem(140.0))
                .flex_shrink_0()
                .text_size(ui_rem(11.0))
                .text_color(theme.components.text_muted)
                .whitespace_nowrap()
                .truncate()
                .child(cat_text),
        );
    }

    if is_command_pinnable(spec.id.as_str()) {
        let is_pinned = pinned_commands.iter().any(|id| id == spec.id.as_str());
        let at_limit = !is_pinned && pinned_commands.len() >= MAX_PINNED_COMMANDS;
        let pin_tooltip = if is_pinned {
            i18n.msg_shared(PaletteKey::TooltipUnpinFromTopBar)
        } else if at_limit {
            i18n.msg_shared(PaletteKey::TooltipPinnedLimitReached)
        } else {
            i18n.msg_shared(PaletteKey::TooltipPinToTopBar)
        };
        let pin_sink = sink.clone();
        let pin_cmd_id = spec.id.clone();
        let mut pin_btn = IconButton::new(("cp-item-pin", idx), IconName::Pin, &theme.components)
            .variant(ButtonVariant::Ghost)
            .box_size(22.0)
            .icon_size(ICON_SM)
            .radius(5.0)
            .active(is_pinned)
            .disabled(at_limit)
            .tooltip(pin_tooltip)
            .motion(policy);
        if !at_limit {
            pin_btn = pin_btn.on_click(move |window, cx| {
                cx.stop_propagation();
                pin_sink(
                    ACTIONS.message(PaletteMsg::TogglePinCommand(pin_cmd_id.clone())),
                    window,
                    cx,
                );
            });
        }
        trailing = trailing.child(
            div()
                .flex_shrink_0()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(pin_btn),
        );
    }

    row = row.trailing(trailing);

    div().w_full().flex_shrink_0().px(ui_rem(8.0)).child(row)
}

fn render_local_tab_row(
    idx: usize,
    is_selected: bool,
    split_enabled: bool,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    policy: MotionPolicy,
    sink: &HostActionSink,
) -> Div {
    let open_sink = sink.clone();
    let split_sink = sink.clone();

    let mut row = ListRow::new(
        ("cp-item", idx),
        i18n.msg_shared(PaletteKey::LocalTabTitle),
        &theme.components,
    )
    .icon(IconName::Terminal)
    .selected(is_selected)
    .compact(true)
    .motion(policy)
    .on_click(move |window, cx| {
        open_sink(
            ACTIONS.message(PaletteMsg::ExecuteLocalTab { split: false }),
            window,
            cx,
        );
    });

    if split_enabled {
        let split_btn = render_split_action_button(idx, i18n, theme, policy, move |window, cx| {
            split_sink(
                ACTIONS.message(PaletteMsg::ExecuteLocalTab { split: true }),
                window,
                cx,
            );
        });
        row = row.trailing(split_btn);
    }

    div().w_full().flex_shrink_0().px(ui_rem(8.0)).child(row)
}

#[allow(
    clippy::too_many_arguments,
    reason = "quick-connect row renderer threads index, entry, selection/split flags, i18n, theme, policy, and sink"
)]
fn render_quick_connect_row(
    idx: usize,
    entry: &QuickConnectEntry,
    is_selected: bool,
    split_enabled: bool,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    policy: MotionPolicy,
    sink: &HostActionSink,
) -> Div {
    let open_sink = sink.clone();
    let split_sink = sink.clone();
    let open_target = entry.target.clone();
    let split_target = entry.target.clone();

    let icon_source = if entry.is_direct {
        IconSource::from(IconName::Zap)
    } else if let Some(path) = &entry.icon_path {
        IconSource::from(path.clone())
    } else {
        IconSource::from(IconName::Server)
    };

    let has_trailing = entry.favorite || entry.badge.is_some() || split_enabled;
    let trailing = has_trailing.then(|| {
        let mut right = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(ui_rem(6.0))
            .flex_shrink_0();

        if entry.favorite {
            right = right.child(Icon::new(IconName::Star, 12.0, theme.warning));
        }

        if let Some(badge) = &entry.badge {
            right = right.child(
                Badge::new(badge.clone(), &theme.components)
                    .tone(if entry.is_direct {
                        Tone::Accent
                    } else {
                        Tone::Neutral
                    })
                    .max_width(110.0)
                    .size(ControlSize::Xs),
            );
        }

        if split_enabled {
            right = right.child(render_split_action_button(
                idx,
                i18n,
                theme,
                policy,
                move |window, cx| {
                    split_sink(
                        ACTIONS.message(PaletteMsg::ExecuteSplit(split_target.clone())),
                        window,
                        cx,
                    );
                },
            ));
        }

        right
    });

    let mut row = ListRow::new(("cp-item", idx), entry.title.clone(), &theme.components)
        .icon(icon_source)
        .selected(is_selected)
        .compact(true)
        .motion(policy)
        .on_click(move |window, cx| {
            open_sink(
                ACTIONS.message(PaletteMsg::ExecuteOpenTab(open_target.clone())),
                window,
                cx,
            );
        });

    if let Some(right) = trailing {
        row = row.trailing(right);
    }

    if let Some(tag_color) = resolve_color_tag(entry.color_tag.as_deref(), theme) {
        row = row.status_color(tag_color);
    }

    if !entry.subtitle.is_empty() && entry.subtitle != entry.title {
        row = row.subtitle(entry.subtitle.clone());
    }

    div().w_full().flex_shrink_0().px(ui_rem(8.0)).child(row)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::SessionTarget;
    use pawsh_plugin_api::PluginHost;
    use std::rc::Rc;

    #[test]
    fn palette_results_children_disable_flex_shrink() {
        let theme = ResolvedTheme::core_default();
        let policy = MotionPolicy::instant();
        let i18n = PluginHost::new().i18n().snapshot();
        let sink: HostActionSink = Rc::new(|_, _, _| {});

        assert_eq!(
            render_empty_state(
                SharedString::new_static("No results"),
                Some(SharedString::new_static("empty")),
                Some(SharedString::new_static("Clear")),
                &theme,
                policy,
                &sink
            )
            .style()
            .flex_shrink,
            Some(0.0)
        );
        assert_eq!(
            render_section_header(SharedString::new_static("Commands"), true, &theme)
                .style()
                .flex_shrink,
            Some(0.0)
        );
        assert_eq!(
            render_section_header(SharedString::new_static("Commands"), false, &theme)
                .style()
                .flex_shrink,
            Some(0.0)
        );

        let spec = CommandSpec::new("test.cmd", "pawsh.test", "Test");
        assert_eq!(
            render_command_row(0, &spec, false, &[], &i18n, &theme, policy, &sink)
                .style()
                .flex_shrink,
            Some(0.0)
        );

        assert_eq!(
            render_local_tab_row(1, false, true, &i18n, &theme, policy, &sink)
                .style()
                .flex_shrink,
            Some(0.0)
        );

        let entry = QuickConnectEntry {
            id: "test-host".to_string(),
            provider_id: "ssh".to_string(),
            title: "prod-01".to_string(),
            subtitle: "ops@10.0.0.1".to_string(),
            badge: Some("Prod".to_string()),
            icon_path: None,
            color_tag: None,
            favorite: false,
            is_direct: false,
            target: SessionTarget::local_default(),
            edit_command: None,
            delete_command: None,
        };
        assert_eq!(
            render_quick_connect_row(2, &entry, false, true, &i18n, &theme, policy, &sink)
                .style()
                .flex_shrink,
            Some(0.0)
        );
    }

    #[gpui_kit::test]
    fn command_palette_card_hugs_small_and_clamps_large_lists_without_empty_footer_tail(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use gpui_kit::{AppContext as _, Context, Pixels, Render, Window, size};
        use pawsh_core::{TabId, ThemeTone, WindowId};
        use pawsh_plugin_api::{CommandRegistry, ServiceRegistry};
        use pawsh_ui::{ActiveSessionsDisplay, ChromeLayoutState, TerminalSettings};

        struct PaletteLayoutHarness {
            item_count: usize,
            viewport: gpui_kit::Size<Pixels>,
            scroll_handle: VirtualScrollHandle,
        }

        impl Render for PaletteLayoutHarness {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
                let theme = Arc::new(ResolvedTheme::core_default());
                let policy = MotionPolicy::instant();
                let i18n = PluginHost::new().i18n().snapshot();
                let sink: HostActionSink = Rc::new(|_, _, _| {});
                let mut commands = CommandRegistry::new();
                for i in 0..self.item_count {
                    commands.register(
                        CommandSpec::new(
                            format!("test.cmd.{i}"),
                            "pawsh.test",
                            format!("Command Entry {i}"),
                        )
                        .with_category("General"),
                    );
                }
                let services = ServiceRegistry::new();
                let overlay_id = pawsh_plugin_api::OverlayId::new(OVERLAY_ID);
                let term_settings = TerminalSettings::default();
                let view = WorkspaceRenderView {
                    window_id: WindowId::new(),
                    theme: &theme,
                    motion: &policy,
                    i18n: &i18n,
                    system_tone: ThemeTone::Dark,
                    system_accent: None,
                    terminal_settings: &term_settings,
                    active_sessions_display: ActiveSessionsDisplay::default(),
                    chrome_layout: ChromeLayoutState::default(),
                    tabs: &[],
                    active_tab: TabId::new(),
                    active_pane: None,
                    active_session: None,
                    active_cursor: None,
                    active_env_style: None,
                    all_sessions: &[],
                    zoomed_pane: None,
                    font_zoom_percent: None,
                    window_focused: true,
                    viewport_size: self.viewport,
                    active_overlay: Some(&overlay_id),
                    active_popover: None,
                    settings_open: false,
                    active_settings_tab: None,
                    active_settings_sub_section: None,
                    settings_highlight_anchor: None,
                    mcp_server_enabled: false,
                    reduce_motion: true,
                    commands: &commands,
                    quick_connect: &[],
                    plugin_descriptors: &[],
                    services: &services,
                };
                let query = TextEditState::default();
                let pending = Cell::new(false);
                let modal_el = render_command_palette_modal_with_scroll(
                    &query,
                    0,
                    true,
                    Some((&self.scroll_handle, &pending)),
                    &view,
                    &sink,
                );
                div().size_full().relative().child(modal_el)
            }
        }

        // 1. 30 commands in a 1280x800 window (matches the reported screenshot scenario):
        //    results list clamps to 340px and stays scrollable, without stretching past 340px.
        let handle = VirtualScrollHandle::new();
        let win = cx.open_window(size(px(1280.0), px(800.0)), {
            let h = handle.clone();
            move |_, _| PaletteLayoutHarness {
                item_count: 30,
                viewport: size(px(1280.0), px(800.0)),
                scroll_handle: h,
            }
        });
        cx.run_until_parked();
        let _ = cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx));

        let list_b_30 = handle.bounds();
        assert!(
            (f32::from(list_b_30.size.height) - 340.0).abs() <= 2.0,
            "30-item command palette results must clamp to 340px, got {}",
            f32::from(list_b_30.size.height)
        );
        assert!(
            f32::from(handle.max_offset().y) > 400.0,
            "30-item command palette must remain scrollable, max_offset={:?}",
            handle.max_offset()
        );

        // 2. 2 commands: results list hugs tightly (well under 340px).
        let _ = win.update(cx, |h, _, cx| {
            h.item_count = 2;
            cx.notify();
        });
        cx.run_until_parked();
        let _ = cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx));

        let list_b_2 = handle.bounds();
        assert!(
            f32::from(list_b_2.size.height) < 180.0,
            "2-item command palette results must hug tightly (<180px), got {}",
            f32::from(list_b_2.size.height)
        );
    }
}
