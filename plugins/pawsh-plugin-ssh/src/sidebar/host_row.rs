//! Saved/imported SSH host profile rows and empty/zero-match states.

use super::SshSidebarRenderCtx;
use super::collect_direct_connect_entries;
use super::header::render_quiet_meta_label;
use crate::folders::SshHostDragPayload;
use crate::folders::SshHostDragPreview;
use crate::folders::normalize_optional_folder_path;
use crate::i18n::SshKey;
use crate::latency::SessionLatencySample;
use crate::latency::render_sidebar_latency_badge;
use crate::session_banner::render_legacy_compat_badge_with_i18n;
use crate::state::SshUiMessage;
use crate::state::profile_sidebar_subtitle;
use crate::ui_plugin::ACTIONS;
use gpui_kit::AnyElement;
use gpui_kit::AppContext;
use gpui_kit::FontWeight;
use gpui_kit::Hsla;
use gpui_kit::InteractiveElement;
use gpui_kit::IntoElement;
use gpui_kit::MouseButton;
use gpui_kit::ParentElement;
use gpui_kit::SharedString;
use gpui_kit::StatefulInteractiveElement;
use gpui_kit::Styled;
use gpui_kit::div;
use pawsh_plugin_api::ConnectionProviderMeta;
use pawsh_plugin_api::HostAction;
use pawsh_ssh::EnvironmentPreset;
use pawsh_ssh::SshEnvironmentTag;
use pawsh_ssh::SshProfile;
use pawsh_ui::HostActionSink;
use pawsh_ui::I18nUiExt;
use pawsh_ui::IconName;
use pawsh_ui::ResolvedTheme;
use pawsh_ui::WorkspaceRenderView;
use pawsh_ui::components::Button;
use pawsh_ui::components::ButtonVariant;
use pawsh_ui::components::ControlSize;
use pawsh_ui::components::EmptyState;
use pawsh_ui::components::IconButton;
use pawsh_ui::components::IconSource;
use pawsh_ui::components::ListRow;
use pawsh_ui::components::TooltipView;
use pawsh_ui::hsla_relative_luminance;
use pawsh_ui::motion::MotionPolicy;
use pawsh_ui::motion::lerp_hsla;
use pawsh_ui::motion::with_hover_motion;
use pawsh_ui::render_icon;
use pawsh_ui::resolve_color_tag;
use pawsh_ui::rgb_to_hsla;
use pawsh_ui::ui_rem;
use std::rc::Rc;
use std::sync::Arc;

#[allow(
    clippy::too_many_arguments,
    reason = "saved/imported profile row renderer accepts profile, source/sync flags, hover group, indent depth, folder state, latency sample, and render context"
)]
pub(super) fn render_profile_row(
    profile: &Arc<SshProfile>,
    is_imported: bool,
    sync_enabled: bool,
    grp: SharedString,
    indent_depth: usize,
    in_folder_tree: bool,
    latency: Option<&SessionLatencySample>,
    ctx: &SshSidebarRenderCtx,
) -> AnyElement {
    let theme = ctx.theme.as_ref();
    let i18n = ctx.i18n.as_ref();
    let motion = ctx.motion;
    let sink = &ctx.sink;
    let ct = &theme.components;
    let key = profile.id.as_u64();
    let row_ns = if is_imported {
        "ssh-imp-row"
    } else {
        "ssh-sav-row"
    };
    let split_ns = if is_imported {
        "ssh-imp-split"
    } else {
        "ssh-sav-split"
    };
    let edit_ns = if is_imported {
        "ssh-imp-edit"
    } else {
        "ssh-sav-edit"
    };

    let tag_color = resolve_color_tag(profile.color_tag.as_deref(), theme);

    // Zero SshProfile clones — only cheap atomic Arc::clone handles!
    let p_click = Arc::clone(profile);
    let p_split = Arc::clone(profile);
    let p_edit = Arc::clone(profile);
    let p_del_id = profile.id.clone();
    let p_fav_id = profile.id.clone();
    let p_pill_fav_id = profile.id.clone();

    let click_sink = Rc::clone(sink);
    let split_sink = Rc::clone(sink);
    let edit_sink = Rc::clone(sink);
    let del_sink = Rc::clone(sink);
    let fav_sink = Rc::clone(sink);
    let pill_fav_sink = Rc::clone(sink);

    let mut trailing = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(ui_rem(4.0))
        .flex_shrink_0();
    let mut has_trailing = false;

    if !is_imported && profile.favorite {
        has_trailing = true;
        let fav_hover_bg = theme.control_hover_bg;
        let fav_active_bg = theme.control_active_bg;
        let fav_tip = I18nUiExt::msg(i18n, SshKey::TooltipFavoriteRemove);
        let comp_copy = *ct;
        let warn_fg = theme.warning;
        trailing = trailing.child(with_hover_motion(
            ("ssh-sav-fav-hover", key),
            true,
            &motion,
            move |hover_t| {
                div()
                    .id(("ssh-sav-fav", key))
                    .w(ui_rem(18.0))
                    .h(ui_rem(18.0))
                    .rounded(ui_rem(4.0))
                    .bg(lerp_hsla(
                        gpui_kit::transparent_black(),
                        fav_hover_bg,
                        hover_t,
                    ))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .active(move |s| s.bg(fav_active_bg))
                    .tooltip(TooltipView::for_text(fav_tip, &comp_copy, motion))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_ev, window, cx| {
                        cx.stop_propagation();
                        fav_sink(
                            ACTIONS.message(SshUiMessage::ToggleProfileFavorite(p_fav_id.clone())),
                            window,
                            cx,
                        );
                    })
                    .child(render_icon(IconName::Star, 12.5, warn_fg))
            },
        ));
    }

    if profile.legacy_compatibility {
        has_trailing = true;
        trailing = trailing.child(render_legacy_compat_badge_with_i18n(theme, i18n));
    }

    if let Some(env) = profile.environment.as_ref().filter(|e| e.enabled) {
        has_trailing = true;
        let (env_fg, env_bg) = resolve_env_pill_colors(env, theme);
        trailing = trailing.child(
            div()
                .flex_shrink_0()
                .max_w(ui_rem(72.0))
                .px(ui_rem(5.0))
                .py(ui_rem(1.0))
                .rounded(ui_rem(4.0))
                .bg(env_bg)
                .text_size(ui_rem(9.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(env_fg)
                .whitespace_nowrap()
                .truncate()
                .child(env.effective_label().to_string()),
        );
    }

    if let Some(sample) = latency {
        has_trailing = true;
        trailing = trailing.child(render_sidebar_latency_badge(
            ("ssh-prof-rtt", key),
            sample,
            theme,
            i18n,
        ));
    }

    if !is_imported && profile.sync_with_ssh_config && profile.ssh_config_alias.is_some() {
        has_trailing = true;
        trailing = trailing.child(render_quiet_meta_label(".ssh", true, ct));
    }

    if !in_folder_tree
        && let Some(group) = &profile.group
        && !group.trim().is_empty()
    {
        has_trailing = true;
        trailing = trailing.child(render_quiet_meta_label(group.clone(), false, ct));
    }

    let edit_tip = I18nUiExt::msg(
        i18n,
        if is_imported {
            SshKey::TooltipCloneHost
        } else {
            SshKey::TooltipEditHost
        },
    );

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

    if !is_imported {
        if profile.totp.as_ref().is_some_and(|t| t.enabled) {
            let totp_sink = Rc::clone(sink);
            let p_totp = Arc::clone(profile);
            action_pill = action_pill.child(
                IconButton::new(("ssh-sav-pill-totp", key), IconName::ShieldCheck, ct)
                    .variant(ButtonVariant::Ghost)
                    .box_size(21.0)
                    .icon_size(13.0)
                    .tooltip(I18nUiExt::msg(i18n, SshKey::TooltipOpenTotp))
                    .motion(motion)
                    .on_click(move |window, cx| {
                        totp_sink(
                            ACTIONS.message(SshUiMessage::OpenTotpViewer(Arc::clone(&p_totp))),
                            window,
                            cx,
                        );
                    }),
            );
        }
        let fav_tip = I18nUiExt::msg(
            i18n,
            if profile.favorite {
                SshKey::TooltipFavoriteRemove
            } else {
                SshKey::TooltipFavoriteAdd
            },
        );
        let move_sink = Rc::clone(sink);
        let p_move = Arc::clone(profile);
        action_pill = action_pill
            .child(
                IconButton::new(("ssh-sav-pill-fav", key), IconName::Star, ct)
                    .variant(ButtonVariant::Ghost)
                    .active(profile.favorite)
                    .box_size(21.0)
                    .icon_size(13.0)
                    .tooltip(fav_tip)
                    .motion(motion)
                    .on_click(move |window, cx| {
                        cx.stop_propagation();
                        pill_fav_sink(
                            ACTIONS.message(SshUiMessage::ToggleProfileFavorite(
                                p_pill_fav_id.clone(),
                            )),
                            window,
                            cx,
                        );
                    }),
            )
            .child(
                IconButton::new(("ssh-sav-move-folder", key), IconName::Folder, ct)
                    .variant(ButtonVariant::Ghost)
                    .box_size(21.0)
                    .icon_size(13.0)
                    .tooltip(I18nUiExt::msg(i18n, SshKey::TooltipMoveToFolder))
                    .motion(motion)
                    .on_click(move |window, cx| {
                        cx.stop_propagation();
                        move_sink(
                            ACTIONS
                                .message(SshUiMessage::OpenMoveToFolderModal(Arc::clone(&p_move))),
                            window,
                            cx,
                        );
                    }),
            );
    }

    if ctx.peers.show_split {
        action_pill = action_pill.child(
            IconButton::new((split_ns, key), IconName::SplitHorizontal, ct)
                .variant(ButtonVariant::Ghost)
                .box_size(21.0)
                .icon_size(13.0)
                .tooltip(I18nUiExt::msg(i18n, SshKey::TooltipConnectSplit))
                .motion(motion)
                .on_click(move |window, cx| {
                    cx.stop_propagation();
                    split_sink(
                        ACTIONS.message(SshUiMessage::ConnectProfileInSplit(Arc::clone(&p_split))),
                        window,
                        cx,
                    );
                }),
        );
    }

    action_pill = action_pill.child(
        IconButton::new((edit_ns, key), IconName::Edit, ct)
            .variant(ButtonVariant::Ghost)
            .box_size(21.0)
            .icon_size(13.0)
            .tooltip(edit_tip)
            .motion(motion)
            .on_click(move |window, cx| {
                cx.stop_propagation();
                edit_sink(
                    ACTIONS.message(SshUiMessage::OpenEditHostModal(Arc::clone(&p_edit))),
                    window,
                    cx,
                );
            }),
    );

    if !is_imported || sync_enabled {
        let del_ns = if is_imported {
            "ssh-imp-del"
        } else {
            "ssh-sav-del"
        };
        action_pill = action_pill.child(
            IconButton::new((del_ns, key), IconName::Trash, ct)
                .variant(ButtonVariant::Ghost)
                .danger_hover(true)
                .box_size(21.0)
                .icon_size(13.0)
                .tooltip(I18nUiExt::msg(i18n, SshKey::TooltipDeleteHost))
                .motion(motion)
                .on_click(move |window, cx| {
                    cx.stop_propagation();
                    del_sink(
                        ACTIONS.message(SshUiMessage::DeleteProfile(p_del_id.clone())),
                        window,
                        cx,
                    );
                }),
        );
    }

    let actions = div()
        .absolute()
        .top_0()
        .bottom_0()
        .right(ui_rem(6.0))
        .flex()
        .items_center()
        .invisible()
        .group_hover(grp.clone(), Styled::visible)
        .child(action_pill);

    let mut row = ListRow::new((row_ns, key), profile.display_name(), ct)
        .subtitle(profile_sidebar_subtitle(profile))
        .icon(IconName::Server)
        .compact(true)
        .motion(motion)
        .on_click(move |window, cx| {
            click_sink(
                ACTIONS.message(SshUiMessage::ConnectProfile(Arc::clone(&p_click))),
                window,
                cx,
            );
        });

    if let Some(color) = tag_color {
        row = row.status_color(color);
    }
    if has_trailing {
        row = row.trailing(trailing);
    }

    let indent_px = (indent_depth.min(5) as f32) * 12.0;
    let mut wrapper = div()
        .id((
            if is_imported {
                "ssh-imp-wrap"
            } else {
                "ssh-sav-wrap"
            },
            key,
        ))
        .group(grp)
        .relative()
        .ml(ui_rem(6.0 + indent_px))
        .mr(ui_rem(6.0))
        .child(row)
        .child(actions);

    if !is_imported {
        let drag_payload = SshHostDragPayload {
            profile_id: profile.id.clone(),
            host_name: profile.display_name(),
            current_folder: normalize_optional_folder_path(profile.group.as_deref()),
        };
        let preview_accent = tag_color.unwrap_or(theme.accent);
        let preview_bg = ct.popover_bg;
        let preview_fg = ct.text;
        let preview_muted = ct.text_muted;
        let preview_border = preview_accent.alpha(0.75);
        wrapper = wrapper.on_drag(drag_payload, move |payload, _, _, cx| {
            let label = SharedString::from(payload.host_name.clone());
            let folder_hint = payload
                .current_folder
                .as_ref()
                .map(|f| SharedString::from(f.clone()));
            cx.new(|_| SshHostDragPreview {
                label,
                folder_hint,
                accent: preview_accent,
                bg: preview_bg,
                fg: preview_fg,
                muted_fg: preview_muted,
                border: preview_border,
            })
        });
    }

    wrapper.into_any_element()
}

pub(super) fn resolve_env_pill_colors(
    env: &SshEnvironmentTag,
    theme: &ResolvedTheme,
) -> (Hsla, Hsla) {
    let is_light = theme.components.is_light;
    if let Some(hex) = env.effective_top_bar_color()
        && let Ok(rgb) = pawsh_core::parse_hex_color(hex)
    {
        let mut fg = rgb_to_hsla(rgb, 1.0);
        let lum = hsla_relative_luminance(fg);
        if is_light && lum > 0.55 {
            fg.l = (fg.l * 0.62).clamp(0.18, 0.42);
        } else if !is_light && lum < 0.16 {
            fg.l = (fg.l + 0.32).clamp(0.58, 0.82);
        }
        return (fg, rgb_to_hsla(rgb, if is_light { 0.14 } else { 0.18 }));
    }
    match env.preset {
        EnvironmentPreset::Production => (theme.danger, theme.danger_tint()),
        EnvironmentPreset::Staging => (theme.warning, theme.warning_tint()),
        EnvironmentPreset::Development => (
            theme.success,
            theme.success.alpha(if is_light { 0.12 } else { 0.16 }),
        ),
        EnvironmentPreset::Testing => (theme.accent, theme.accent_subtle_bg),
        EnvironmentPreset::Sandbox | EnvironmentPreset::Custom(_) => {
            let mag = rgb_to_hsla(theme.palette.ansi.magenta, 1.0);
            (mag, mag.alpha(if is_light { 0.12 } else { 0.16 }))
        }
    }
}

pub(super) fn render_empty_hosts_state(
    view: &WorkspaceRenderView<'_>,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> gpui_kit::Div {
    let ct = &view.theme.components;
    let add_sink = Rc::clone(sink);
    let import_sink = Rc::clone(sink);
    div()
        .mx(ui_rem(8.0))
        .flex()
        .flex_col()
        .gap(ui_rem(6.0))
        .child(
            EmptyState::new(view.msg(SshKey::SidebarEmptyTitle), ct)
                .icon(IconName::Server)
                .description(view.msg(SshKey::SidebarEmptySubtitle))
                .action(view.msg(SshKey::SidebarAddHost), move |window, cx| {
                    add_sink(ACTIONS.message(SshUiMessage::OpenNewHostModal), window, cx);
                })
                .motion(motion),
        )
        .child(
            Button::new(
                "ssh-sidebar-empty-import",
                view.msg(SshKey::SidebarImportHosts),
                ct,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Sm)
            .icon(IconName::FileInput)
            .full_width()
            .motion(motion)
            .on_click(move |window, cx| {
                import_sink(ACTIONS.message(SshUiMessage::OpenHostImporter), window, cx);
            }),
        )
}

pub(super) fn render_empty_connections_state(
    view: &WorkspaceRenderView<'_>,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> gpui_kit::Div {
    let ct = &view.theme.components;
    let menu_sink = Rc::clone(sink);
    let import_sink = Rc::clone(sink);
    div()
        .mx(ui_rem(8.0))
        .flex()
        .flex_col()
        .gap(ui_rem(6.0))
        .child(
            EmptyState::new(view.msg(SshKey::SidebarConnectionsEmptyTitle), ct)
                .icon(IconName::Server)
                .action(
                    view.msg(SshKey::SidebarNewConnectionBtn),
                    move |window, cx| {
                        menu_sink(
                            ACTIONS.message(SshUiMessage::ToggleNewConnectionMenu),
                            window,
                            cx,
                        );
                    },
                )
                .motion(motion),
        )
        .child(
            Button::new(
                "ssh-sidebar-empty-import",
                view.msg(SshKey::SidebarImportHosts),
                ct,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Sm)
            .icon(IconName::FileInput)
            .full_width()
            .motion(motion)
            .on_click(move |window, cx| {
                import_sink(ACTIONS.message(SshUiMessage::OpenHostImporter), window, cx);
            }),
        )
}

pub(super) fn render_empty_provider_state(
    meta: &ConnectionProviderMeta,
    title: &SharedString,
    view: &WorkspaceRenderView<'_>,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> gpui_kit::Div {
    let ct = &view.theme.components;
    let icon: IconSource = meta
        .icon_path
        .as_ref()
        .map_or_else(|| IconName::Terminal.into(), |p| IconSource::new(p.clone()));
    let mut empty = EmptyState::new(view.fmt(SshKey::provider_empty_title(title.as_ref())), ct)
        .icon(icon)
        .motion(motion);

    if let Some(ref create_cmd) = meta.primary_create_command {
        let create_sink = Rc::clone(sink);
        let cmd = create_cmd.clone();
        empty = empty.action(
            view.fmt(SshKey::provider_empty_action(title.as_ref())),
            move |window, cx| {
                create_sink(HostAction::InvokeCommand(cmd.clone()), window, cx);
            },
        );
    }

    div().mx(ui_rem(8.0)).child(empty)
}

pub(super) fn render_zero_match_state(
    query: &str,
    type_filter: Option<&str>,
    view: &WorkspaceRenderView<'_>,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> gpui_kit::Div {
    let ct = &view.theme.components;
    let mut box_el = div()
        .mx(ui_rem(10.0))
        .mt(ui_rem(4.0))
        .flex()
        .flex_col()
        .gap(ui_rem(8.0))
        .child(
            EmptyState::new(view.fmt(SshKey::no_matches(query)), ct)
                .icon(IconName::Search)
                .motion(motion),
        );

    let direct_entries = collect_direct_connect_entries(query, type_filter, view);
    for (idx, entry) in direct_entries.into_iter().enumerate() {
        let qc_sink = Rc::clone(sink);
        let target_click = entry.target.clone();
        let icon: IconSource = entry
            .icon_path
            .map_or_else(|| IconName::Zap.into(), IconSource::new);
        box_el = box_el.child(
            Button::new(("ssh-sidebar-quick-connect-match", idx), entry.title, ct)
                .variant(ButtonVariant::Subtle)
                .size(ControlSize::Sm)
                .icon(icon)
                .full_width()
                .motion(motion)
                .on_click(move |window, cx| {
                    qc_sink(
                        ACTIONS.message(SshUiMessage::ConnectSessionTarget(target_click.clone())),
                        window,
                        cx,
                    );
                }),
        );
    }

    box_el
}
