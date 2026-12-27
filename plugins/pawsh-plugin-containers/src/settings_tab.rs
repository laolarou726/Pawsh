//! Bilingual `Containers` Preferences tab contributed by `pawsh.containers`.

use crate::PLUGIN_ID;
use crate::discovery::DiscoverySnapshot;
use crate::i18n::ContainersKey;
use crate::model::{ContainersPluginConfig, DiscoverySource};
use crate::ui_plugin::ContainersUiMsg;
use gpui_kit::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement, Styled, div, px,
};
use pawsh_plugin_api::HostAction;
use pawsh_ui::components::{
    Badge, Button, ButtonVariant, Card, ControlSize, SectionHeader, SegmentedControl,
    SegmentedItem, SettingRow, SettingsGroup, StatusDot, ToggleRow, Tone,
};
use pawsh_ui::ui_rem;
use pawsh_ui::{HostActionSink, IconName, WorkspaceRenderView};
use std::rc::Rc;

/// Renders the `Containers` Preferences tab.
pub fn render_containers_settings_tab(
    config: &ContainersPluginConfig,
    snapshot: &DiscoverySnapshot,
    active_source: &DiscoverySource,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme;
    let ct = &theme.components;
    let motion = view.effective_motion();
    let refresh_sink = Rc::clone(sink);
    let scope_badge = match active_source {
        DiscoverySource::Local => view.msg(ContainersKey::SidebarSourceLocal),
        DiscoverySource::Remote(r) => view.fmt(ContainersKey::sidebar_remote_banner(&r.label)),
    };

    let runtime_rows = [
        (
            "Docker",
            config.docker_binary.as_str(),
            snapshot.docker_available,
            snapshot.docker_error.as_deref(),
        ),
        (
            "Podman",
            config.podman_binary.as_str(),
            snapshot.podman_available,
            snapshot.podman_error.as_deref(),
        ),
        (
            "nerdctl",
            config.nerdctl_binary.as_str(),
            snapshot.nerdctl_available,
            snapshot.nerdctl_error.as_deref(),
        ),
        (
            "Kubernetes",
            config.kubectl_binary.as_str(),
            snapshot.kubectl_available,
            snapshot.kubectl_error.as_deref(),
        ),
    ];

    let mut runtimes_col = div().w_full().flex().flex_col().gap(px(8.0));
    for (idx, (label, binary, available, error)) in runtime_rows.into_iter().enumerate() {
        let (badge_key, tone) = if !available {
            (ContainersKey::SettingsBadgeMissing, Tone::Neutral)
        } else if error.is_some() {
            (ContainersKey::SettingsBadgeError, Tone::Warning)
        } else {
            (ContainersKey::SettingsBadgeAvailable, Tone::Success)
        };
        runtimes_col = runtimes_col.child(
            div()
                .id(("containers-settings-rt", idx))
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .child(StatusDot::from_tone(tone, ct).size(6.5))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .min_w_0()
                                        .text_size(ui_rem(12.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(theme.text)
                                        .truncate()
                                        .child(label),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .text_size(ui_rem(11.0))
                                        .text_color(theme.text_muted)
                                        .truncate()
                                        .child(binary.to_string()),
                                ),
                        ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .child(Badge::new(view.msg(badge_key), ct).tone(tone)),
                ),
        );
    }

    runtimes_col = runtimes_col.child(
        div().pt(px(4.0)).flex().justify_end().child(
            Button::new(
                "containers-settings-refresh",
                view.msg(ContainersKey::SettingsRefreshNow),
                ct,
            )
            .variant(ButtonVariant::Subtle)
            .size(ControlSize::Sm)
            .icon(IconName::RefreshCw)
            .disabled(snapshot.refreshing)
            .motion(motion)
            .on_click(move |window, cx| {
                refresh_sink(
                    HostAction::plugin_message(PLUGIN_ID, ContainersUiMsg::RefreshNow),
                    window,
                    cx,
                );
            }),
        ),
    );

    // Shell presets
    let shell_options = ["/bin/bash", "/bin/sh", "/bin/zsh", "/bin/ash"];
    let shell_selected = shell_options
        .iter()
        .position(|&s| s == config.default_shell)
        .unwrap_or(0);
    let shell_sink = Rc::clone(sink);
    let shell_seg = SegmentedControl::new(
        "containers-settings-shell",
        shell_options
            .iter()
            .map(|&s| SegmentedItem::new(s))
            .collect(),
        shell_selected,
        ct,
    )
    .size(ControlSize::Sm)
    .motion(motion)
    .on_change(move |idx, window, cx| {
        if let Some(&sh) = shell_options.get(idx) {
            shell_sink(
                HostAction::plugin_message(
                    PLUGIN_ID,
                    ContainersUiMsg::SetDefaultShell(sh.to_string()),
                ),
                window,
                cx,
            );
        }
    });

    // Tail presets
    let tail_options: [u32; 4] = [100, 200, 500, 1000];
    let tail_selected = tail_options
        .iter()
        .position(|&n| n == config.default_log_tail)
        .unwrap_or(1);
    let tail_sink = Rc::clone(sink);
    let tail_seg = SegmentedControl::new(
        "containers-settings-tail",
        tail_options
            .iter()
            .map(|n| SegmentedItem::new(n.to_string()))
            .collect(),
        tail_selected,
        ct,
    )
    .size(ControlSize::Sm)
    .motion(motion)
    .on_change(move |idx, window, cx| {
        if let Some(&n) = tail_options.get(idx) {
            tail_sink(
                HostAction::plugin_message(PLUGIN_ID, ContainersUiMsg::SetDefaultLogTail(n)),
                window,
                cx,
            );
        }
    });

    // Refresh interval presets
    let refresh_options: [u64; 5] = [0, 10, 15, 30, 60];
    let refresh_selected = refresh_options
        .iter()
        .position(|&s| s == config.auto_refresh_secs)
        .unwrap_or(2);
    let interval_sink = Rc::clone(sink);
    let off_label = view.msg(ContainersKey::SettingsAutoRefreshOff);
    let refresh_seg = SegmentedControl::new(
        "containers-settings-interval",
        refresh_options
            .iter()
            .map(|&s| {
                if s == 0 {
                    SegmentedItem::new(off_label.clone())
                } else {
                    SegmentedItem::new(format!("{s}s"))
                }
            })
            .collect(),
        refresh_selected,
        ct,
    )
    .size(ControlSize::Sm)
    .motion(motion)
    .on_change(move |idx, window, cx| {
        if let Some(&secs) = refresh_options.get(idx) {
            interval_sink(
                HostAction::plugin_message(PLUGIN_ID, ContainersUiMsg::SetAutoRefreshSecs(secs)),
                window,
                cx,
            );
        }
    });

    let ts_sink = Rc::clone(sink);
    let stopped_sink = Rc::clone(sink);
    let all_ns_sink = Rc::clone(sink);
    let remote_disc_sink = Rc::clone(sink);
    let follow_remote_sink = Rc::clone(sink);

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(14.0))
        .child(
            SectionHeader::new(view.msg(ContainersKey::SettingsSecRuntimes), ct)
                .trailing(scope_badge),
        )
        .child(
            Card::new(ct)
                .padding(12.0)
                .motion(motion)
                .child(runtimes_col),
        )
        .child(SectionHeader::new(
            view.msg(ContainersKey::SettingsSecExec),
            ct,
        ))
        .child(
            SettingsGroup::new(ct)
                .motion(motion)
                .child(
                    SettingRow::new(
                        "containers-settings-shell-row",
                        view.msg(ContainersKey::SettingsDefaultShellTitle),
                        ct,
                    )
                    .stacked(true)
                    .control(shell_seg)
                    .motion(motion),
                )
                .child(
                    SettingRow::new(
                        "containers-settings-tail-row",
                        view.msg(ContainersKey::SettingsLogTailTitle),
                        ct,
                    )
                    .stacked(true)
                    .control(tail_seg)
                    .motion(motion),
                )
                .child(
                    ToggleRow::new(
                        "containers-settings-timestamps",
                        view.msg(ContainersKey::SettingsLogTimestampsTitle),
                        config.log_timestamps,
                        ct,
                    )
                    .motion(motion)
                    .on_toggle(move |window, cx| {
                        ts_sink(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                ContainersUiMsg::ToggleLogTimestamps,
                            ),
                            window,
                            cx,
                        );
                    }),
                ),
        )
        .child(SectionHeader::new(
            view.msg(ContainersKey::SettingsSecDiscovery),
            ct,
        ))
        .child(
            SettingsGroup::new(ct)
                .motion(motion)
                .child(
                    SettingRow::new(
                        "containers-settings-interval-row",
                        view.msg(ContainersKey::SettingsAutoRefreshTitle),
                        ct,
                    )
                    .stacked(true)
                    .control(refresh_seg)
                    .motion(motion),
                )
                .child(
                    ToggleRow::new(
                        "containers-settings-stopped",
                        view.msg(ContainersKey::SettingsShowStoppedTitle),
                        config.show_stopped_containers,
                        ct,
                    )
                    .motion(motion)
                    .on_toggle(move |window, cx| {
                        stopped_sink(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                ContainersUiMsg::ToggleShowStopped,
                            ),
                            window,
                            cx,
                        );
                    }),
                )
                .child(
                    ToggleRow::new(
                        "containers-settings-all-ns",
                        view.msg(ContainersKey::SettingsAllNamespacesTitle),
                        config.all_namespaces,
                        ct,
                    )
                    .motion(motion)
                    .on_toggle(move |window, cx| {
                        all_ns_sink(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                ContainersUiMsg::ToggleAllNamespaces,
                            ),
                            window,
                            cx,
                        );
                    }),
                )
                .child(
                    ToggleRow::new(
                        "containers-settings-remote-discovery",
                        view.msg(ContainersKey::SettingsRemoteDiscoveryTitle),
                        config.remote_discovery_enabled,
                        ct,
                    )
                    .motion(motion)
                    .on_toggle(move |window, cx| {
                        remote_disc_sink(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                ContainersUiMsg::ToggleRemoteDiscovery,
                            ),
                            window,
                            cx,
                        );
                    }),
                )
                .child(
                    ToggleRow::new(
                        "containers-settings-follow-remote",
                        view.msg(ContainersKey::SettingsFollowRemoteTitle),
                        config.follow_active_remote,
                        ct,
                    )
                    .indent(true)
                    .disabled(!config.remote_discovery_enabled)
                    .motion(motion)
                    .on_toggle(move |window, cx| {
                        follow_remote_sink(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                ContainersUiMsg::ToggleFollowActiveRemote,
                            ),
                            window,
                            cx,
                        );
                    }),
                ),
        )
        .into_any_element()
}
