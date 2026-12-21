//! Bilingual `Containers` Preferences tab contributed by `pawsh.containers`.

use crate::PLUGIN_ID;
use crate::discovery::DiscoverySnapshot;
use crate::model::ContainersPluginConfig;
use crate::ui_plugin::ContainersUiMsg;
use gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement, Styled, div, px,
};
use pawsh_plugin_api::HostAction;
use pawsh_ui::components::{
    Badge, Button, ButtonVariant, Card, ControlSize, Divider, SectionHeader, SegmentedControl,
    SegmentedItem, StatusDot, ToggleRow, Tone,
};
use pawsh_ui::{HostActionSink, IconName, WorkspaceRenderView};
use std::rc::Rc;

/// Renders the `Containers` Preferences tab.
pub fn render_containers_settings_tab(
    config: &ContainersPluginConfig,
    snapshot: &DiscoverySnapshot,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme;
    let ct = &theme.components;
    let motion = view.effective_motion();
    let refresh_sink = Rc::clone(sink);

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
            "Kubernetes (kubectl)",
            config.kubectl_binary.as_str(),
            snapshot.kubectl_available,
            snapshot.kubectl_error.as_deref(),
        ),
    ];

    let mut runtimes_col = div().w_full().flex().flex_col().gap(px(8.0));
    for (idx, (label, binary, available, error)) in runtime_rows.into_iter().enumerate() {
        let (badge_key, tone) = if !available {
            ("containers.settings.badge_missing", Tone::Neutral)
        } else if error.is_some() {
            ("containers.settings.badge_error", Tone::Warning)
        } else {
            ("containers.settings.badge_available", Tone::Success)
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
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .child(StatusDot::from_tone(tone, ct).size(6.5))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(theme.text)
                                        .child(label),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .text_color(theme.text_muted)
                                        .child(binary.to_string()),
                                ),
                        ),
                )
                .child(Badge::new(view.t(badge_key).into_owned(), ct).tone(tone)),
        );
    }

    runtimes_col = runtimes_col.child(
        div().pt(px(4.0)).flex().justify_end().child(
            Button::new(
                "containers-settings-refresh",
                view.t("containers.settings.refresh_now").into_owned(),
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
    let off_label = view.t("containers.settings.auto_refresh_off").into_owned();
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

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(14.0))
        .child(SectionHeader::new(
            view.t("containers.settings.sec_runtimes").into_owned(),
            ct,
        ))
        .child(
            Card::new(ct)
                .padding(12.0)
                .motion(motion)
                .child(runtimes_col),
        )
        .child(SectionHeader::new(
            view.t("containers.settings.sec_exec").into_owned(),
            ct,
        ))
        .child(
            Card::new(ct).padding(12.0).motion(motion).child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.text)
                                    .child(
                                        view.t("containers.settings.default_shell_title")
                                            .into_owned(),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(theme.text_muted)
                                    .child(
                                        view.t("containers.settings.default_shell_desc")
                                            .into_owned(),
                                    ),
                            )
                            .child(shell_seg),
                    )
                    .child(Divider::horizontal(ct))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.text)
                                    .child(
                                        view.t("containers.settings.log_tail_title").into_owned(),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(theme.text_muted)
                                    .child(
                                        view.t("containers.settings.log_tail_desc").into_owned(),
                                    ),
                            )
                            .child(tail_seg),
                    )
                    .child(Divider::horizontal(ct))
                    .child(
                        ToggleRow::new(
                            "containers-settings-timestamps",
                            view.t("containers.settings.log_timestamps_title")
                                .into_owned(),
                            config.log_timestamps,
                            ct,
                        )
                        .subtitle(
                            view.t("containers.settings.log_timestamps_desc")
                                .into_owned(),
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
            ),
        )
        .child(SectionHeader::new(
            view.t("containers.settings.sec_discovery").into_owned(),
            ct,
        ))
        .child(
            Card::new(ct).padding(12.0).motion(motion).child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.text)
                                    .child(
                                        view.t("containers.settings.auto_refresh_title")
                                            .into_owned(),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(theme.text_muted)
                                    .child(
                                        view.t("containers.settings.auto_refresh_desc")
                                            .into_owned(),
                                    ),
                            )
                            .child(refresh_seg),
                    )
                    .child(Divider::horizontal(ct))
                    .child(
                        ToggleRow::new(
                            "containers-settings-stopped",
                            view.t("containers.settings.show_stopped_title")
                                .into_owned(),
                            config.show_stopped_containers,
                            ct,
                        )
                        .subtitle(view.t("containers.settings.show_stopped_desc").into_owned())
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
                    .child(Divider::horizontal(ct))
                    .child(
                        ToggleRow::new(
                            "containers-settings-all-ns",
                            view.t("containers.settings.all_namespaces_title")
                                .into_owned(),
                            config.all_namespaces,
                            ct,
                        )
                        .subtitle(
                            view.t("containers.settings.all_namespaces_desc")
                                .into_owned(),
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
                    ),
            ),
        )
        .into_any_element()
}
