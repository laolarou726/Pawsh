//! Section headers, footer actions, badge helpers, and quick-connect rows.

use super::SshSidebarRenderCtx;
use super::hash_str_key;
use super::transport_fallback_icon;
use crate::i18n::SshKey;
use crate::state::SshUiMessage;
use crate::ui_plugin::ACTIONS;
use gpui_kit::AnyElement;
use gpui_kit::FontWeight;
use gpui_kit::InteractiveElement;
use gpui_kit::IntoElement;
use gpui_kit::MouseButton;
use gpui_kit::ParentElement;
use gpui_kit::SharedString;
use gpui_kit::StatefulInteractiveElement;
use gpui_kit::Styled;
use gpui_kit::Window;
use gpui_kit::div;
use pawsh_core::CoreKey;
use pawsh_plugin_api::ConnectionProviderMeta;
use pawsh_plugin_api::HostAction;
use pawsh_plugin_api::QuickConnectEntry;
use pawsh_ui::HostActionSink;
use pawsh_ui::I18nUiExt;
use pawsh_ui::IconName;
use pawsh_ui::ResolvedTheme;
use pawsh_ui::components::ButtonVariant;
use pawsh_ui::components::Icon;
use pawsh_ui::components::IconButton;
use pawsh_ui::components::IconSource;
use pawsh_ui::components::ListRow;
use pawsh_ui::components::TooltipView;
use pawsh_ui::motion::MotionPolicy;
use pawsh_ui::motion::lerp_hsla;
use pawsh_ui::motion::with_hover_motion;
use pawsh_ui::render_icon;
use pawsh_ui::resolve_color_tag;
use pawsh_ui::ui_rem;
use std::rc::Rc;

pub(super) fn render_footer_text_action(
    id: &'static str,
    icon: IconName,
    label: SharedString,
    tooltip: SharedString,
    ct: &pawsh_ui::ComponentTheme,
    motion: MotionPolicy,
    on_click: impl Fn(&mut Window, &mut gpui_kit::App) + 'static,
) -> AnyElement {
    let comp = *ct;
    let hover_bg = comp.control_hover;
    let active_bg = comp.control_active;
    let rest_fg = comp.text_muted;
    let hover_fg = comp.text;
    let radius_sm = comp.radius_sm;
    let click_cb = Rc::new(on_click);

    with_hover_motion((id, 1usize), true, &motion, move |hover_t| {
        let bg = lerp_hsla(gpui_kit::transparent_black(), hover_bg, hover_t);
        let fg = lerp_hsla(rest_fg, hover_fg, hover_t);
        let cb = Rc::clone(&click_cb);
        div()
            .id(id)
            .h(ui_rem(24.0))
            .min_w(ui_rem(0.0))
            .px(ui_rem(6.5))
            .rounded(ui_rem(radius_sm))
            .bg(bg)
            .flex()
            .flex_row()
            .items_center()
            .gap(ui_rem(4.5))
            .cursor_pointer()
            .active(move |s| s.bg(active_bg))
            .tooltip(TooltipView::for_text(tooltip.clone(), &comp, motion))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                cb(window, cx);
            })
            .child(render_icon(icon, 13.0, fg))
            .child(
                div()
                    .min_w(ui_rem(0.0))
                    .text_size(ui_rem(11.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(fg)
                    .whitespace_nowrap()
                    .truncate()
                    .child(label.clone()),
            )
    })
    .into_any_element()
}

pub(super) fn render_quiet_meta_label(
    label: impl Into<SharedString>,
    monospace: bool,
    ct: &pawsh_ui::ComponentTheme,
) -> AnyElement {
    let mono_family = if cfg!(target_os = "macos") {
        "Menlo"
    } else if cfg!(target_os = "windows") {
        "Consolas"
    } else {
        "monospace"
    };
    let mut el = div()
        .flex_shrink_0()
        .max_w(ui_rem(74.0))
        .text_size(ui_rem(10.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(ct.text_muted.alpha(0.62))
        .whitespace_nowrap()
        .truncate();
    if monospace {
        el = el.font_family(mono_family);
    }
    el.child(label.into()).into_any_element()
}

fn looks_like_short_hex_id(s: &str) -> bool {
    let len = s.len();
    (8..=12).contains(&len)
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Returns `true` when every non-empty badge in `entries` shares the exact same simple tag
/// (e.g. every container in the Containers section is `"Docker"`), making per-row badge
/// repetition pure visual noise.
pub(crate) fn is_section_badge_homogeneous(entries: &[QuickConnectEntry]) -> bool {
    let mut first: Option<&str> = None;
    for entry in entries {
        let Some(raw) = entry.badge.as_deref() else {
            continue;
        };
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.contains('·') || trimmed.to_ascii_lowercase().contains("logs") {
            return false;
        }
        match first {
            None => first = Some(trimmed),
            Some(prev) if !prev.eq_ignore_ascii_case(trimmed) => return false,
            Some(_) => {}
        }
    }
    first.is_some()
}

/// Decides whether a `QuickConnectEntry`'s badge carries genuine distinguishing signal inside
/// its sidebar section rather than repeating the section header or row title.
pub(crate) fn should_show_sidebar_badge(
    badge: &str,
    entry_title: &str,
    section_title: &str,
    section_short_name: &str,
    section_is_homogeneous: bool,
) -> bool {
    let trimmed = badge.trim();
    if trimmed.is_empty() {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    if trimmed.contains('·') || lower.contains("logs") {
        return true;
    }
    if entry_title.to_ascii_lowercase().contains(&lower) {
        return false;
    }
    let sec_title_lower = section_title.to_ascii_lowercase();
    let sec_short_lower = section_short_name.to_ascii_lowercase();
    if lower == sec_short_lower || lower == sec_title_lower || sec_title_lower.starts_with(&lower) {
        return false;
    }
    !section_is_homogeneous
}

/// Formats a `QuickConnectEntry` subtitle cleanly for the narrow sidebar by removing duplicated
/// titles, redundant trailing Docker/Podman container ID hashes, and default Mosh UDP ranges.
pub(crate) fn format_sidebar_entry_subtitle(entry: &QuickConnectEntry) -> Option<String> {
    let trimmed = entry.subtitle.trim();
    if trimmed.is_empty() {
        return None;
    }

    if entry.provider_id == "containers"
        && matches!(entry.target.transport_id.as_str(), "docker" | "podman")
    {
        let parts: Vec<&str> = trimmed.split(" · ").map(str::trim).collect();
        if parts.len() >= 2 && looks_like_short_hex_id(parts[parts.len() - 1]) {
            let short_id = parts[parts.len() - 1];
            let prefix = &parts[..parts.len() - 1];
            if prefix.len() == 1 {
                let image = prefix[0];
                let image_base = image.strip_suffix(":latest").unwrap_or(image);
                if image.eq_ignore_ascii_case(entry.title.trim())
                    || image_base.eq_ignore_ascii_case(entry.title.trim())
                {
                    let compact_len = short_id.len().min(8);
                    return Some(short_id[..compact_len].to_string());
                }
                return Some(image.to_string());
            }
            return Some(prefix.join(" · "));
        }
        return Some(trimmed.to_string());
    }

    if entry.provider_id == "mosh"
        && let Some(addr) = trimmed.strip_suffix(" · UDP 60000:61000")
        && !addr.is_empty()
    {
        return Some(addr.to_string());
    }

    if trimmed.eq_ignore_ascii_case(entry.title.trim()) {
        return None;
    }

    Some(trimmed.to_string())
}

#[allow(
    clippy::too_many_arguments,
    reason = "collapsible section header renderer accepts id/title/count/collapsed state, badge, trailing controls, theme, motion, and sink"
)]
pub(super) fn render_collapsible_section_header(
    id_prefix: &'static str,
    section_key: &str,
    title: SharedString,
    count: usize,
    collapsed: bool,
    badge: Option<AnyElement>,
    trailing_controls: Vec<AnyElement>,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &theme.components;
    let key_hash = hash_str_key(section_key);
    let hdr_grp = SharedString::from(format!("{id_prefix}-g-{key_hash:x}"));
    let sec_owned = section_key.to_string();
    let toggle_sink = Rc::clone(sink);
    let hover_bg = ct.control_hover;
    let text_muted = ct.text_muted;
    let radius_sm = ct.radius_sm;
    let chevron_deg = if collapsed { 0.0 } else { 90.0 };
    let has_trailing = !trailing_controls.is_empty();

    let right_controls = has_trailing.then(|| {
        let mut right = div()
            .flex_shrink_0()
            .flex()
            .flex_row()
            .items_center()
            .gap(ui_rem(2.0))
            .invisible()
            .group_hover(hdr_grp.clone(), Styled::visible)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        for ctrl in trailing_controls {
            right = right.child(ctrl);
        }
        right
    });

    let row = with_hover_motion((id_prefix, key_hash), true, &motion, move |hover_t| {
        let mut left = div()
            .id(("conn-sec-hdr-toggle", key_hash))
            .flex_1()
            .min_w(ui_rem(0.0))
            .h_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(ui_rem(5.0))
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, window, cx| {
                toggle_sink(
                    ACTIONS.message(SshUiMessage::ToggleSidebarSection(sec_owned.clone())),
                    window,
                    cx,
                );
            })
            .child(
                Icon::new(IconName::ChevronRight, 10.0, text_muted.alpha(0.62))
                    .rotate_deg(chevron_deg),
            )
            .child(
                div()
                    .min_w(ui_rem(0.0))
                    .text_size(ui_rem(11.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(text_muted.alpha(0.84))
                    .whitespace_nowrap()
                    .truncate()
                    .child(title),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(ui_rem(10.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(text_muted.alpha(0.46))
                    .child(count.to_string()),
            );

        if let Some(badge_el) = badge {
            left = left.child(div().flex_shrink_0().child(badge_el));
        }

        let mut bar = div()
            .group(hdr_grp)
            .mx(ui_rem(6.0))
            .px(ui_rem(6.0))
            .h(ui_rem(24.0))
            .rounded(ui_rem(radius_sm))
            .bg(lerp_hsla(gpui_kit::transparent_black(), hover_bg, hover_t))
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(ui_rem(4.0))
            .child(left);
        if let Some(right) = right_controls {
            bar = bar.child(right);
        }
        bar
    });

    row.into_any_element()
}

#[allow(
    clippy::too_many_arguments,
    reason = "quick-connect row renderer accepts entry, provider metadata, section context, and owned render context"
)]
pub(super) fn render_quick_connect_row(
    entry: &QuickConnectEntry,
    meta: &ConnectionProviderMeta,
    section_title: &str,
    section_short_name: &str,
    section_is_homogeneous: bool,
    ctx: &SshSidebarRenderCtx,
) -> AnyElement {
    let theme = ctx.theme.as_ref();
    let i18n = ctx.i18n.as_ref();
    let motion = ctx.motion;
    let sink = &ctx.sink;
    let ct = &theme.components;
    let key = hash_str_key(&entry.id);
    let grp = SharedString::from(format!("conn-qc-g-{key:x}"));
    let tag_color = resolve_color_tag(entry.color_tag.as_deref(), theme);
    let icon: IconSource = entry
        .icon_path
        .as_ref()
        .or(meta.icon_path.as_ref())
        .map_or_else(
            || transport_fallback_icon(&entry.target.transport_id).into(),
            |path| IconSource::new(path.clone()),
        );

    let click_target = entry.target.clone();
    let split_target = entry.target.clone();
    let click_sink = Rc::clone(sink);
    let split_sink = Rc::clone(sink);

    let mut trailing = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(ui_rem(4.0))
        .flex_shrink_0();
    let mut has_trailing = false;
    if entry.favorite {
        has_trailing = true;
        trailing = trailing.child(render_icon(IconName::Star, 12.5, theme.warning));
    }
    if let Some(ref badge) = entry.badge
        && should_show_sidebar_badge(
            badge,
            &entry.title,
            section_title,
            section_short_name,
            section_is_homogeneous,
        )
    {
        has_trailing = true;
        trailing = trailing.child(render_quiet_meta_label(badge.clone(), false, ct));
    }

    let peers = ctx.peers;
    let fallback_manage_cmd = if entry.edit_command.is_none() && !entry.is_direct {
        meta.primary_create_command.as_ref()
    } else {
        None
    };
    let has_hover_actions = peers.show_split
        || entry.edit_command.is_some()
        || entry.delete_command.is_some()
        || fallback_manage_cmd.is_some();
    let actions = has_hover_actions.then(|| {
        let mut action_pill = div()
            .px(ui_rem(2.0))
            .py(ui_rem(1.5))
            .rounded(ui_rem(ct.radius_sm))
            .bg(ct.popover_bg)
            .border_1()
            .border_color(ct.border_overlay)
            .shadow(ct.control_shadow())
            .flex()
            .flex_row()
            .items_center()
            .gap(ui_rem(2.0))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());

        if peers.show_split {
            action_pill = action_pill.child(
                IconButton::new(("conn-qc-split", key), IconName::SplitHorizontal, ct)
                    .variant(ButtonVariant::Ghost)
                    .box_size(21.0)
                    .icon_size(13.0)
                    .tooltip(I18nUiExt::msg(i18n, SshKey::TooltipConnectSplit))
                    .motion(motion)
                    .on_click(move |window, cx| {
                        cx.stop_propagation();
                        split_sink(
                            ACTIONS.message(SshUiMessage::ConnectSessionTargetInSplit(
                                split_target.clone(),
                            )),
                            window,
                            cx,
                        );
                    }),
            );
        }

        if let Some(ref edit_cmd) = entry.edit_command {
            let edit_sink = Rc::clone(sink);
            let cmd = edit_cmd.clone();
            action_pill = action_pill.child(
                IconButton::new(("conn-qc-edit", key), IconName::Edit, ct)
                    .variant(ButtonVariant::Ghost)
                    .box_size(21.0)
                    .icon_size(13.0)
                    .tooltip(I18nUiExt::msg(i18n, CoreKey::CommonEdit))
                    .motion(motion)
                    .on_click(move |window, cx| {
                        cx.stop_propagation();
                        edit_sink(HostAction::InvokeCommand(cmd.clone()), window, cx);
                    }),
            );
        } else if let Some(manage_cmd) = fallback_manage_cmd {
            let manage_sink = Rc::clone(sink);
            let cmd = manage_cmd.clone();
            action_pill = action_pill.child(
                IconButton::new(("conn-qc-manage", key), IconName::Sliders, ct)
                    .variant(ButtonVariant::Ghost)
                    .box_size(21.0)
                    .icon_size(13.0)
                    .tooltip(I18nUiExt::msg(i18n, SshKey::TooltipManageConnections))
                    .motion(motion)
                    .on_click(move |window, cx| {
                        cx.stop_propagation();
                        manage_sink(HostAction::InvokeCommand(cmd.clone()), window, cx);
                    }),
            );
        }

        if let Some(ref del_cmd) = entry.delete_command {
            let del_sink = Rc::clone(sink);
            let cmd = del_cmd.clone();
            action_pill = action_pill.child(
                IconButton::new(("conn-qc-del", key), IconName::Trash, ct)
                    .variant(ButtonVariant::Ghost)
                    .danger_hover(true)
                    .box_size(21.0)
                    .icon_size(13.0)
                    .tooltip(I18nUiExt::msg(i18n, CoreKey::CommonDelete))
                    .motion(motion)
                    .on_click(move |window, cx| {
                        cx.stop_propagation();
                        del_sink(HostAction::InvokeCommand(cmd.clone()), window, cx);
                    }),
            );
        }

        div()
            .absolute()
            .top_0()
            .bottom_0()
            .right(ui_rem(6.0))
            .flex()
            .items_center()
            .invisible()
            .group_hover(grp.clone(), Styled::visible)
            .child(action_pill)
    });

    let mut row = ListRow::new(("conn-qc-row", key), entry.title.clone(), ct)
        .icon(icon)
        .compact(true)
        .motion(motion)
        .on_click(move |window, cx| {
            click_sink(
                ACTIONS.message(SshUiMessage::ConnectSessionTarget(click_target.clone())),
                window,
                cx,
            );
        });
    if let Some(sub) = format_sidebar_entry_subtitle(entry) {
        row = row.subtitle(sub);
    }
    if let Some(color) = tag_color {
        row = row.status_color(color);
    }
    if has_trailing {
        row = row.trailing(trailing);
    }

    let mut wrapper = div().group(grp).relative().mx(ui_rem(6.0)).child(row);
    if let Some(actions) = actions {
        wrapper = wrapper.child(actions);
    }
    wrapper.into_any_element()
}
