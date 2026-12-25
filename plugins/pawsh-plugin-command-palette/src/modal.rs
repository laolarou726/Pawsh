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
    AnimationExt, AnyElement, Div, InteractiveElement, IntoElement, MouseButton, ParentElement,
    ScrollHandle, SharedString, StatefulInteractiveElement, Styled, div, point, px,
};
use pawsh_core::I18nSnapshot;
use pawsh_plugin_api::{CommandId, CommandSpec, HostAction, QuickConnectEntry, SnippetSummary};
use pawsh_ui::components::{
    Badge, ButtonVariant, ControlSize, Divider, EmptyState, Icon, IconButton, IconSource, ListRow,
    SearchInput, SectionHeader, TextEditState, Tone,
};
use pawsh_ui::motion::{MotionPolicy, PrepaintMotionElement, SmoothScrollExt};
use pawsh_ui::ui_rem;
use pawsh_ui::{
    AcrylicBackdrop, AcrylicSurfaceKind, HostActionSink, I18nUiExt, ICON_SM, ICON_TOOLBAR,
    IconName, LocalizedTextExt, ResolvedTheme, WhenExt, WorkspaceRenderView, resolve_color_tag,
};
use std::cell::Cell;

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

    let vp_w: f32 = view.viewport_size.width.into();
    let max_visible = if vp_w > 1.0 && vp_w < 840.0 * view.ui_scale() {
        4
    } else {
        pinned_commands.len()
    };

    let policy = view.effective_motion();
    let btn_box = if view.chrome_layout.compact_bars {
        22.0
    } else {
        26.0
    };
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
            run_sink(HostAction::InvokeCommand(cmd_id_run.clone()), window, cx);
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
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            PaletteMsg::UnpinCommand(cmd_id_unpin.clone()),
                        ),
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

    let mut btn = IconButton::new(
        "titlebar-command-palette",
        IconName::Search,
        &view.theme.components,
    )
    .variant(ButtonVariant::Ghost)
    .box_size(26.0)
    .icon_size(ICON_TOOLBAR)
    .radius(6.0)
    .active(is_open)
    .motion(policy)
    .on_click(move |window, cx| {
        toggle_sink(
            HostAction::InvokeCommand(CommandId::from(CMD_TOGGLE_PALETTE)),
            window,
            cx,
        );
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

/// Renders the full-window scrim and motion-aware responsive Command Palette modal with
/// keyboard selection scroll tracking.
pub fn render_command_palette_modal_with_scroll(
    query_state: &TextEditState,
    selected: usize,
    input_focused: bool,
    scroll: Option<(&ScrollHandle, &Cell<bool>)>,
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
    scroll: Option<(&ScrollHandle, &Cell<bool>)>,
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
    let snippet_provider = resolve_snippet_provider(view.services);
    let items = build_palette_items_with_snippets(
        trimmed,
        view.commands,
        view.quick_connect,
        snippet_provider.as_deref(),
        Some(i18n),
    );
    let selected_idx = if items.is_empty() {
        0
    } else {
        selected.min(items.len() - 1)
    };

    let scale = view.ui_scale();
    let vw = f32::from(view.viewport_size.width);
    let vh = f32::from(view.viewport_size.height);
    let card_w = if vw > 1.0 {
        (560.0 * scale).min((vw - 32.0).max(300.0))
    } else {
        560.0 * scale
    };
    let top_pad = if vh > 1.0 {
        (vh * 0.12).clamp(24.0, 84.0 * scale)
    } else {
        84.0 * scale
    };
    let results_max_h = if vh > 1.0 {
        (vh - top_pad - (56.0 + 30.0 + 20.0) * scale).clamp(80.0 * scale, 340.0 * scale)
    } else {
        340.0 * scale
    };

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
        focus_sink(
            HostAction::plugin_message(PLUGIN_ID, PaletteMsg::FocusInput),
            window,
            cx,
        );
    })
    .on_selection_change(move |anchor, cursor, window, cx| {
        select_sink(
            HostAction::plugin_message(PLUGIN_ID, PaletteMsg::SetSelection { anchor, cursor }),
            window,
            cx,
        );
    })
    .on_clear(move |window, cx| {
        clear_sink(
            HostAction::plugin_message(PLUGIN_ID, PaletteMsg::ClearQuery),
            window,
            cx,
        );
    });

    if !trimmed.is_empty() {
        search_input = search_input.result_count(items.len().to_string());
    }

    // Generous omni-search input header
    let input_row = div()
        .id("command-palette-input-row")
        .w_full()
        .flex_shrink_0()
        .px(px(12.0))
        .py(px(10.0))
        .border_b_1()
        .border_color(components.border_divider)
        .child(search_input);

    // Scrollable results list grouped by section
    let mut results = div()
        .id("command-palette-results")
        .min_h(px(0.0))
        .max_h(px(results_max_h))
        .w_full()
        .overflow_y_scroll()
        .py(px(6.0))
        .flex()
        .flex_col()
        .gap(px(2.0));

    let mut selected_child_ix = None;
    if items.is_empty() {
        results = results.child(render_empty_state(
            empty_title,
            empty_hint,
            (!trimmed.is_empty()).then_some(clear_label),
            theme,
            policy,
            sink,
        ));
    } else {
        let mut last_section: Option<PaletteSection> = None;
        let mut child_ix = 0usize;
        for (idx, item) in items.iter().enumerate() {
            let section = item.section();
            if last_section != Some(section) {
                last_section = Some(section);
                results = results.child(render_section_header(
                    i18n.msg_shared(section.key()),
                    idx == 0,
                    theme,
                ));
                child_ix += 1;
            }
            if idx == selected_idx {
                selected_child_ix = Some(child_ix);
            }
            results = results.child(render_palette_item(
                idx,
                item,
                idx == selected_idx,
                split_enabled,
                pinned_commands,
                i18n,
                theme,
                policy,
                sink,
            ));
            child_ix += 1;
        }
    }

    if let Some((handle, pending)) = scroll
        && pending.replace(false)
    {
        if selected_idx == 0 {
            handle.set_offset(point(px(0.0), px(0.0)));
            if selected_child_ix.is_some() {
                handle.scroll_to_item(0);
            }
        } else if let Some(ci) = selected_child_ix {
            handle.scroll_to_item(ci);
        }
    }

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
        .gap(px(8.0))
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

    if card_w >= 380.0 * scale {
        footer = footer.child(
            Badge::new(view.msg(PaletteKey::FooterCommandsPrefix), components)
                .tone(Tone::Neutral)
                .bordered(true)
                .size(ControlSize::Xs),
        );
    }

    // Elevated frosted modal card (top-anchored, responsive up to 560px)
    let exiting = view
        .active_overlay
        .is_none_or(|id| id.as_str() != OVERLAY_ID);

    let mut card = div()
        .id("command-palette-card")
        .w(px(card_w))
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
        .child(results.smooth_scroll_opt(scroll.map(|(h, _)| h)))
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
        .pt(px(top_pad))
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
                dismiss_sink(
                    HostAction::plugin_message(PLUGIN_ID, PaletteMsg::Close),
                    window,
                    cx,
                );
            })
            .on_mouse_down(MouseButton::Right, move |_ev, window, cx| {
                dismiss_right_sink(
                    HostAction::plugin_message(PLUGIN_ID, PaletteMsg::Close),
                    window,
                    cx,
                );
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
            clear_sink(
                HostAction::plugin_message(PLUGIN_ID, PaletteMsg::ClearQuery),
                window,
                cx,
            );
        });
    }
    div().w_full().flex_shrink_0().child(empty)
}

fn render_section_header(label: SharedString, is_first: bool, theme: &ResolvedTheme) -> Div {
    div()
        .w_full()
        .flex_shrink_0()
        .px(px(14.0))
        .pt(if is_first { px(4.0) } else { px(10.0) })
        .pb(px(3.0))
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
            render_snippet_row(idx, snippet, is_selected, i18n, theme, policy, sink)
                .into_any_element()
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
    i18n: &I18nSnapshot,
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
    let badge_text = snippet
        .folder
        .as_deref()
        .filter(|f| !f.trim().is_empty())
        .map_or_else(
            || i18n.msg_shared(PaletteKey::BadgeSnippet),
            SharedString::new,
        );

    let row = ListRow::new(("cp-item", idx), snippet.title.clone(), &theme.components)
        .icon(IconName::Code)
        .subtitle(subtitle)
        .selected(is_selected)
        .compact(true)
        .trailing(
            Badge::new(badge_text, &theme.components)
                .tone(Tone::Accent)
                .bordered(false)
                .max_width(130.0)
                .size(ControlSize::Xs),
        )
        .motion(policy)
        .on_click(move |window, cx| {
            act(
                HostAction::plugin_message(
                    PLUGIN_ID,
                    PaletteMsg::ExecuteSnippet {
                        id: snippet_id.clone(),
                        execute: auto_execute,
                    },
                ),
                window,
                cx,
            );
        });

    div().w_full().flex_shrink_0().px(px(8.0)).child(row)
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

    let badge = spec
        .shortcut_hint()
        .map(|s| (SharedString::new(s), true))
        .or_else(|| (!cat_text.is_empty()).then_some((cat_text, false)));

    let mut row = ListRow::new(("cp-item", idx), title_text, &theme.components)
        .icon(icon_source)
        .selected(is_selected)
        .compact(true)
        .motion(policy)
        .on_click(move |window, cx| {
            act(
                HostAction::plugin_message(PLUGIN_ID, PaletteMsg::ExecuteCommand(cmd_id.clone())),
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

    if let Some((hint, is_shortcut)) = badge {
        trailing = trailing.child(
            Badge::new(hint, &theme.components)
                .tone(Tone::Neutral)
                .bordered(is_shortcut)
                .monospace(is_shortcut)
                .max_width(140.0)
                .size(ControlSize::Xs),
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
                    HostAction::plugin_message(
                        PLUGIN_ID,
                        PaletteMsg::TogglePinCommand(pin_cmd_id.clone()),
                    ),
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

    div().w_full().flex_shrink_0().px(px(8.0)).child(row)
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
            HostAction::plugin_message(PLUGIN_ID, PaletteMsg::ExecuteLocalTab { split: false }),
            window,
            cx,
        );
    });

    if split_enabled {
        let split_btn = render_split_action_button(idx, i18n, theme, policy, move |window, cx| {
            split_sink(
                HostAction::plugin_message(PLUGIN_ID, PaletteMsg::ExecuteLocalTab { split: true }),
                window,
                cx,
            );
        });
        row = row.trailing(split_btn);
    }

    div().w_full().flex_shrink_0().px(px(8.0)).child(row)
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
            .gap(px(6.0))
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
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            PaletteMsg::ExecuteSplit(split_target.clone()),
                        ),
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
                HostAction::plugin_message(
                    PLUGIN_ID,
                    PaletteMsg::ExecuteOpenTab(open_target.clone()),
                ),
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

    div().w_full().flex_shrink_0().px(px(8.0)).child(row)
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
        };
        assert_eq!(
            render_quick_connect_row(2, &entry, false, true, &i18n, &theme, policy, &sink)
                .style()
                .flex_shrink,
            Some(0.0)
        );
    }
}
