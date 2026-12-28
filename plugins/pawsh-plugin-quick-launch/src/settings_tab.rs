//! Preferences tab for `pawsh.quick_launch`: OS taskbar/dock integration status, enable toggle,
//! launch behavior & menu limits, tracked session source toggles, interactive pinned/recent
//! history manager, manual OS menu sync, and reset defaults.

use crate::PLUGIN_ID;
use crate::i18n::QuickLaunchKey;
use crate::state::{
    MAX_ITEMS_PRESETS, PlatformMenuBackend, QuickLaunchEntry, QuickLaunchMessage,
    QuickLaunchOpenBehavior, QuickLaunchState, transport_badge_label,
};
use gpui_kit::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, div,
};
use pawsh_core::LOCAL_TRANSPORT_ID;
use pawsh_plugin_api::{
    CORE_CMD_SAVE_LAUNCH_CONFIG, CommandId, HostAction, LaunchConfigService, LaunchConfigSource,
    LaunchConfigSummary, PluginActions,
};
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, Card, ControlSize, Divider, Elevation, EmptyState,
    IconButton, SectionHeader, SegmentedControl, SegmentedItem, SegmentedPillStyle, SettingRow,
    SettingsGroup, ToggleRow, Tone, TooltipView,
};
use pawsh_ui::icons::render_icon;
use pawsh_ui::ui_rem;
use pawsh_ui::{HostActionSink, IconName, WorkspaceRenderView};
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

const ACTIONS: PluginActions = PluginActions::new(PLUGIN_ID);

fn dispatch_msg(
    sink: &HostActionSink,
    msg: QuickLaunchMessage,
) -> impl Fn(&mut gpui_kit::Window, &mut gpui_kit::App) + 'static {
    let sink = Rc::clone(sink);
    move |window, cx| {
        sink(ACTIONS.message(msg.clone()), window, cx);
    }
}

fn entry_icon(entry: &QuickLaunchEntry) -> IconName {
    if entry.transport_id == LOCAL_TRANSPORT_ID {
        if entry.local_dir_path().is_some() {
            IconName::Folder
        } else {
            IconName::Terminal
        }
    } else {
        IconName::for_transport(&entry.transport_id)
    }
}

fn render_history_row(
    entry: &QuickLaunchEntry,
    index: usize,
    home_dir: Option<&Path>,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let motion = view.effective_motion();
    let entry_id_open = entry.id.clone();
    let entry_id_pin = entry.id.clone();
    let entry_id_remove = entry.id.clone();

    let subtitle = entry.compact_subtitle(home_dir);
    let badge_tone = if entry.transport_id == LOCAL_TRANSPORT_ID {
        Tone::Neutral
    } else {
        Tone::Accent
    };

    let open_sink = Rc::clone(sink);
    let mut main_area = div()
        .id(("ql-history-open", index))
        .flex_1()
        .min_w(ui_rem(0.0))
        .px(ui_rem(6.0))
        .py(ui_rem(5.0))
        .rounded(ui_rem(ct.radius_sm))
        .cursor_pointer()
        .hover(|s| s.bg(ct.control_hover))
        .tooltip(TooltipView::for_text(
            view.msg(QuickLaunchKey::SettingsHistoryOpenTooltip),
            ct,
            motion,
        ))
        .on_click(move |_ev, window, cx| {
            open_sink(
                ACTIONS.message(QuickLaunchMessage::OpenEntry(entry_id_open.clone())),
                window,
                cx,
            );
        })
        .flex()
        .flex_row()
        .items_center()
        .gap(ui_rem(8.0))
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .child(render_icon(entry_icon(entry), 14.0, ct.text_muted)),
        );

    let mut text_col = div()
        .flex_1()
        .min_w(ui_rem(0.0))
        .flex()
        .flex_col()
        .gap(ui_rem(1.0));

    let mut badge_row = div()
        .flex_shrink_0()
        .flex()
        .flex_row()
        .items_center()
        .gap(ui_rem(4.0))
        .child(
            Badge::new(transport_badge_label(&entry.transport_id), ct)
                .tone(badge_tone)
                .size(ControlSize::Xs),
        );
    if entry.pinned {
        badge_row = badge_row.child(
            Badge::new(view.msg(QuickLaunchKey::SettingsHistoryPinnedBadge), ct)
                .tone(Tone::Warning)
                .size(ControlSize::Xs),
        );
    }

    let title_line = div()
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .gap(ui_rem(6.0))
        .child(
            div()
                .flex_1()
                .min_w(ui_rem(0.0))
                .text_size(ui_rem(12.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(ct.text)
                .whitespace_nowrap()
                .truncate()
                .child(entry.title.clone()),
        )
        .child(badge_row);

    text_col = text_col.child(title_line);
    if let Some(sub) = subtitle {
        text_col = text_col.child(
            div()
                .w_full()
                .min_w(ui_rem(0.0))
                .text_size(ui_rem(11.0))
                .text_color(ct.text_muted)
                .whitespace_nowrap()
                .truncate()
                .child(sub),
        );
    }

    main_area = main_area.child(text_col);

    let pin_tooltip = if entry.pinned {
        view.msg(QuickLaunchKey::SettingsHistoryUnpinTooltip)
    } else {
        view.msg(QuickLaunchKey::SettingsHistoryPinTooltip)
    };
    let pin_icon = if entry.pinned {
        IconName::PinOff
    } else {
        IconName::Pin
    };

    let pin_btn = IconButton::new(("ql-history-pin", index), pin_icon, ct)
        .size(ControlSize::Xs)
        .active(entry.pinned)
        .tooltip(pin_tooltip)
        .motion(motion)
        .on_click(dispatch_msg(
            sink,
            QuickLaunchMessage::TogglePinEntry(entry_id_pin),
        ));

    let remove_btn = IconButton::new(("ql-history-remove", index), IconName::Trash, ct)
        .size(ControlSize::Xs)
        .danger_hover(true)
        .tooltip(view.msg(QuickLaunchKey::SettingsHistoryRemoveTooltip))
        .motion(motion)
        .on_click(dispatch_msg(
            sink,
            QuickLaunchMessage::RemoveEntry(entry_id_remove),
        ));

    div()
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .gap(ui_rem(4.0))
        .child(main_area)
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .flex_row()
                .items_center()
                .gap(ui_rem(2.0))
                .child(pin_btn)
                .child(remove_btn),
        )
        .into_any_element()
}

/// Renders the `Quick Launch` Preferences tab.
pub fn render_settings_tab(
    state: &QuickLaunchState,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let motion = view.effective_motion();
    let cfg = &state.config;
    let child_disabled = !cfg.enabled;
    let home_dir = dirs::home_dir();

    // 1. Platform integration header (+ Flatpak read-only warning only)
    let (platform_label_key, platform_tone) = match state.backend {
        PlatformMenuBackend::WindowsJumpList => {
            (QuickLaunchKey::SettingsPlatformWindows, Tone::Accent)
        }
        PlatformMenuBackend::MacOsDockMenu => (QuickLaunchKey::SettingsPlatformMacos, Tone::Accent),
        PlatformMenuBackend::LinuxDesktopQuicklist => {
            (QuickLaunchKey::SettingsPlatformLinux, Tone::Accent)
        }
        PlatformMenuBackend::LinuxFlatpakReadOnly => {
            (QuickLaunchKey::SettingsPlatformLinux, Tone::Warning)
        }
    };

    let mut header_badges = div()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(ui_rem(6.0))
        .child(
            Badge::new(view.msg(platform_label_key), ct)
                .tone(platform_tone)
                .max_width(170.0)
                .size(ControlSize::Xs),
        );
    if state.sync_feedback_ok && state.last_sync_error.is_none() {
        header_badges = header_badges.child(
            Badge::new(view.msg(QuickLaunchKey::SettingsSyncedBadge), ct)
                .tone(Tone::Success)
                .icon(IconName::Check)
                .size(ControlSize::Xs),
        );
    }

    let general_header = SectionHeader::new(view.msg(QuickLaunchKey::SettingsSectionGeneral), ct)
        .icon(IconName::History)
        .trailing_element(header_badges);

    let general_card = SettingsGroup::new(ct).motion(motion).child(
        ToggleRow::new(
            "ql-enabled",
            view.msg(QuickLaunchKey::SettingsEnabledTitle),
            cfg.enabled,
            ct,
        )
        .motion(motion)
        .on_toggle(dispatch_msg(
            sink,
            QuickLaunchMessage::SetEnabled(!cfg.enabled),
        )),
    );

    let flatpak_banner = (state.backend == PlatformMenuBackend::LinuxFlatpakReadOnly).then(|| {
        Banner::new(
            "ql-platform-banner",
            view.msg(QuickLaunchKey::SettingsPlatformFlatpakHint),
            ct,
        )
        .tone(Tone::Warning)
        .icon(IconName::AppWindow)
        .motion(motion)
    });

    // 2. Launch behavior & limits
    let open_items = vec![
        SegmentedItem::new(view.msg(QuickLaunchKey::SettingsOpenBehaviorReuse)),
        SegmentedItem::new(view.msg(QuickLaunchKey::SettingsOpenBehaviorNewWindow)),
    ];
    let open_sink = Rc::clone(sink);
    let open_control = SegmentedControl::new(
        "ql-open-behavior-seg",
        open_items,
        cfg.open_behavior.index(),
        ct,
    )
    .size(ControlSize::Sm)
    .pill_style(SegmentedPillStyle::Elevated)
    .disabled(child_disabled)
    .motion(motion)
    .on_change(move |idx, window, cx| {
        if let Some(behavior) = QuickLaunchOpenBehavior::from_index(idx) {
            open_sink(
                ACTIONS.message(QuickLaunchMessage::SetOpenBehavior(behavior)),
                window,
                cx,
            );
        }
    });

    let active_max_idx = MAX_ITEMS_PRESETS
        .iter()
        .position(|&n| n == cfg.max_items)
        .unwrap_or_else(|| {
            MAX_ITEMS_PRESETS
                .iter()
                .enumerate()
                .min_by_key(|(_, n)| n.abs_diff(cfg.max_items))
                .map_or(2, |(i, _)| i)
        });
    let max_items_segments: Vec<_> = MAX_ITEMS_PRESETS
        .iter()
        .map(|&n| SegmentedItem::new(n.to_string()))
        .collect();
    let max_sink = Rc::clone(sink);
    let max_control =
        SegmentedControl::new("ql-max-items-seg", max_items_segments, active_max_idx, ct)
            .size(ControlSize::Sm)
            .pill_style(SegmentedPillStyle::Elevated)
            .disabled(child_disabled)
            .motion(motion)
            .on_change(move |idx, window, cx| {
                if let Some(&limit) = MAX_ITEMS_PRESETS.get(idx) {
                    max_sink(
                        ACTIONS.message(QuickLaunchMessage::SetMaxItems(limit)),
                        window,
                        cx,
                    );
                }
            });

    let behavior_card = SettingsGroup::new(ct)
        .motion(motion)
        .child(
            SettingRow::new(
                "ql-open-behavior-row",
                view.msg(QuickLaunchKey::SettingsOpenBehaviorTitle),
                ct,
            )
            .stacked(true)
            .disabled(child_disabled)
            .control(open_control)
            .motion(motion),
        )
        .child(
            SettingRow::new(
                "ql-max-items-row",
                view.msg(QuickLaunchKey::SettingsMaxItemsTitle),
                ct,
            )
            .stacked(true)
            .disabled(child_disabled)
            .control(max_control)
            .motion(motion),
        )
        .child(
            ToggleRow::new(
                "ql-show-quick-tasks",
                view.msg(QuickLaunchKey::SettingsQuickTasksTitle),
                cfg.show_quick_tasks,
                ct,
            )
            .disabled(child_disabled)
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                QuickLaunchMessage::SetShowQuickTasks(!cfg.show_quick_tasks),
            )),
        )
        .child(
            ToggleRow::new(
                "ql-show-launch-configs",
                view.msg(QuickLaunchKey::SettingsShowLaunchConfigsTitle),
                cfg.show_launch_configs,
                ct,
            )
            .disabled(child_disabled)
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                QuickLaunchMessage::SetShowLaunchConfigs(!cfg.show_launch_configs),
            )),
        );

    // 3. Tracked session sources
    let sources_card = SettingsGroup::new(ct)
        .motion(motion)
        .child(
            ToggleRow::new(
                "ql-track-local",
                view.msg(QuickLaunchKey::SettingsTrackLocalTitle),
                cfg.track_local_dirs,
                ct,
            )
            .disabled(child_disabled)
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                QuickLaunchMessage::SetTrackLocalDirs(!cfg.track_local_dirs),
            )),
        )
        .child(
            ToggleRow::new(
                "ql-track-ssh",
                view.msg(QuickLaunchKey::SettingsTrackSshTitle),
                cfg.track_ssh_hosts,
                ct,
            )
            .disabled(child_disabled)
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                QuickLaunchMessage::SetTrackSshHosts(!cfg.track_ssh_hosts),
            )),
        )
        .child(
            ToggleRow::new(
                "ql-track-other",
                view.msg(QuickLaunchKey::SettingsTrackOtherTitle),
                cfg.track_other_transports,
                ct,
            )
            .disabled(child_disabled)
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                QuickLaunchMessage::SetTrackOtherTransports(!cfg.track_other_transports),
            )),
        );

    // 4a. Saved & Project Workspace Launch Configs (from decoupled Core LaunchConfigService)
    let launch_svc = view
        .services
        .get::<Arc<dyn LaunchConfigService>>()
        .map(|b| Arc::clone(&*b));
    let launch_configs: Vec<LaunchConfigSummary> =
        launch_svc.as_ref().map_or_default(|svc| svc.list_configs());
    let save_layout_sink = Rc::clone(sink);
    let launch_configs_header =
        SectionHeader::new(view.msg(QuickLaunchKey::SettingsSectionLaunchConfigs), ct)
            .icon(IconName::Layers)
            .trailing_element(
                Button::new(
                    "ql-save-current-layout",
                    view.msg(QuickLaunchKey::SettingsLaunchConfigsSaveCurrent),
                    ct,
                )
                .variant(ButtonVariant::Ghost)
                .size(ControlSize::Xs)
                .icon(IconName::Plus)
                .motion(motion)
                .on_click(move |window, cx| {
                    save_layout_sink(HostAction::CloseSettings, window, cx);
                    save_layout_sink(
                        HostAction::InvokeCommand(CommandId::new(CORE_CMD_SAVE_LAUNCH_CONFIG)),
                        window,
                        cx,
                    );
                }),
            );

    let launch_configs_card = if launch_configs.is_empty() {
        Card::new(ct)
            .padding(8.0)
            .elevation(Elevation::Flat)
            .motion(motion)
            .child(
                EmptyState::new(view.msg(QuickLaunchKey::SettingsLaunchConfigsEmpty), ct)
                    .icon(IconName::Layers)
                    .motion(motion),
            )
    } else {
        let mut list = div().w_full().flex().flex_col().gap(ui_rem(2.0));
        for (idx, cfg_item) in launch_configs.iter().take(16).enumerate() {
            if idx > 0 {
                list = list.child(Divider::horizontal(ct).margin(1.0));
            }
            let open_cmd = launch_svc.as_ref().map_or_else(
                || cfg_item.launch_command_id(),
                |svc| svc.launch_command_id_for(cfg_item),
            );
            let open_sink = Rc::clone(sink);
            let mut badges = div()
                .flex_shrink_0()
                .flex()
                .flex_row()
                .items_center()
                .gap(ui_rem(4.0))
                .child(
                    Badge::new(
                        view.fmt(QuickLaunchKey::settings_launch_configs_tabs_meta(
                            cfg_item.tab_count,
                            cfg_item.pane_count,
                        )),
                        ct,
                    )
                    .tone(Tone::Neutral)
                    .size(ControlSize::Xs),
                );
            if matches!(cfg_item.source, LaunchConfigSource::RepoWorkspace) {
                badges = badges
                    .child(
                        Badge::new(view.msg(QuickLaunchKey::SettingsLaunchConfigsRepoBadge), ct)
                            .tone(Tone::Accent)
                            .size(ControlSize::Xs),
                    )
                    .child(
                        Badge::new(
                            view.msg(if cfg_item.trusted {
                                QuickLaunchKey::SettingsLaunchConfigsTrustedBadge
                            } else {
                                QuickLaunchKey::SettingsLaunchConfigsUntrustedBadge
                            }),
                            ct,
                        )
                        .tone(if cfg_item.trusted {
                            Tone::Success
                        } else {
                            Tone::Warning
                        })
                        .size(ControlSize::Xs),
                    );
            }
            let mut col = div()
                .flex_1()
                .min_w(ui_rem(0.0))
                .flex()
                .flex_col()
                .gap(ui_rem(1.0))
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(ui_rem(6.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w(ui_rem(0.0))
                                .text_size(ui_rem(12.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(ct.text)
                                .whitespace_nowrap()
                                .truncate()
                                .child(cfg_item.name.clone()),
                        )
                        .child(badges),
                );
            if !cfg_item.description.trim().is_empty() {
                col = col.child(
                    div()
                        .w_full()
                        .min_w(ui_rem(0.0))
                        .text_size(ui_rem(11.0))
                        .text_color(ct.text_muted)
                        .whitespace_nowrap()
                        .truncate()
                        .child(cfg_item.description.clone()),
                );
            }
            list = list.child(
                div()
                    .id(("ql-launch-config-row", idx))
                    .w_full()
                    .px(ui_rem(6.0))
                    .py(ui_rem(5.0))
                    .rounded(ui_rem(ct.radius_sm))
                    .cursor_pointer()
                    .hover(|s| s.bg(ct.control_hover))
                    .tooltip(TooltipView::for_text(
                        view.msg(QuickLaunchKey::SettingsLaunchConfigsOpenTooltip),
                        ct,
                        motion,
                    ))
                    .on_click(move |_ev, window, cx| {
                        open_sink(HostAction::CloseSettings, window, cx);
                        open_sink(HostAction::InvokeCommand(open_cmd.clone()), window, cx);
                    })
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(ui_rem(8.0))
                    .child(render_icon(IconName::Play, 13.0, ct.accent).flex_shrink_0())
                    .child(col),
            );
        }
        Card::new(ct)
            .padding(6.0)
            .elevation(Elevation::Flat)
            .motion(motion)
            .child(list)
    };

    // 4b. Interactive history list
    let total_entries = state.history.entries.len();
    let mut history_header =
        SectionHeader::new(view.msg(QuickLaunchKey::SettingsSectionHistory), ct)
            .icon(IconName::Bookmark);
    if total_entries > 0 {
        history_header = history_header.trailing_element(
            div()
                .flex()
                .items_center()
                .gap(ui_rem(6.0))
                .child(
                    Badge::new(
                        view.fmt(QuickLaunchKey::settings_history_count(total_entries)),
                        ct,
                    )
                    .tone(Tone::Neutral)
                    .size(ControlSize::Xs),
                )
                .child(
                    Button::new(
                        "ql-history-clear",
                        view.msg(QuickLaunchKey::SettingsHistoryClear),
                        ct,
                    )
                    .variant(ButtonVariant::Ghost)
                    .size(ControlSize::Xs)
                    .icon(IconName::Trash)
                    .motion(motion)
                    .on_click(dispatch_msg(sink, QuickLaunchMessage::ClearHistory)),
                ),
        );
    }

    let history_card = if state.history.entries.is_empty() {
        Card::new(ct)
            .padding(8.0)
            .elevation(Elevation::Flat)
            .motion(motion)
            .child(
                EmptyState::new(view.msg(QuickLaunchKey::SettingsHistoryEmptyTitle), ct)
                    .icon(IconName::History)
                    .motion(motion),
            )
    } else {
        let mut list = div().w_full().flex().flex_col().gap(ui_rem(2.0));
        for (idx, entry) in state.history.entries.iter().take(20).enumerate() {
            if idx > 0 {
                list = list.child(Divider::horizontal(ct).margin(1.0));
            }
            list = list.child(render_history_row(
                entry,
                idx,
                home_dir.as_deref(),
                view,
                sink,
            ));
        }
        Card::new(ct)
            .padding(6.0)
            .elevation(Elevation::Flat)
            .motion(motion)
            .child(list)
    };

    // 5. Footer actions
    let footer_row = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(ui_rem(8.0))
        .child(
            Button::new("ql-sync-now", view.msg(QuickLaunchKey::SettingsSyncNow), ct)
                .variant(ButtonVariant::Subtle)
                .size(ControlSize::Sm)
                .icon(IconName::RefreshCw)
                .disabled(child_disabled)
                .motion(motion)
                .on_click(dispatch_msg(sink, QuickLaunchMessage::SyncNow)),
        )
        .child(
            Button::new(
                "ql-reset-defaults",
                view.msg(QuickLaunchKey::SettingsReset),
                ct,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Sm)
            .icon(IconName::RotateCcw)
            .motion(motion)
            .on_click(dispatch_msg(sink, QuickLaunchMessage::ResetDefaults)),
        );

    let section = |header: SectionHeader, body: AnyElement| {
        div()
            .w_full()
            .min_w(ui_rem(0.0))
            .flex()
            .flex_col()
            .gap(ui_rem(6.0))
            .child(header)
            .child(body)
    };

    let mut root = div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .flex_col()
        .gap(ui_rem(14.0))
        .child(section(general_header, general_card.into_any_element()));
    if let Some(banner) = flatpak_banner {
        root = root.child(banner);
    }

    if let Some(ref err_msg) = state.last_sync_error {
        root = root.child(
            Banner::new("ql-sync-error-banner", err_msg.clone(), ct)
                .tone(Tone::Danger)
                .icon(IconName::AlertTriangle)
                .motion(motion),
        );
    }

    root.child(section(
        SectionHeader::new(view.msg(QuickLaunchKey::SettingsSectionBehavior), ct)
            .icon(IconName::Sliders),
        behavior_card.into_any_element(),
    ))
    .child(section(
        SectionHeader::new(view.msg(QuickLaunchKey::SettingsSectionSources), ct)
            .icon(IconName::Layers),
        sources_card.into_any_element(),
    ))
    .child(section(
        launch_configs_header,
        launch_configs_card.into_any_element(),
    ))
    .child(section(history_header, history_card.into_any_element()))
    .child(footer_row)
    .into_any_element()
}
