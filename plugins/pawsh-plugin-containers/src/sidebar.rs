//! Bilingual Docker, Podman & Kubernetes Containers sidebar panel.

use crate::PLUGIN_ID;
use crate::discovery::DiscoverySnapshot;
use crate::model::{
    ContainerInfo, ContainerRuntime, ContainerSessionMode, ContainerState, ContainersPluginConfig,
    DiscoverySource, KubePodInfo, KubePodPhase, RemoteSessionRef,
};
use crate::ui_plugin::{ContainersRuntimeFilter, ContainersUiMsg, ContainersUiState};
use gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    StatefulInteractiveElement, Styled, div, px,
};
use pawsh_core::SplitDirection;
use pawsh_plugin_api::HostAction;
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, Chip, ControlSize, EmptyState, IconButton, SearchInput,
    SectionHeader, StatusDot, Tone,
};
use pawsh_ui::motion::{MotionPolicy, SmoothScrollExt};
use pawsh_ui::{
    GlassTokens, HostActionSink, ICON_SM, ICON_TOOLBAR, IconName, ResolvedTheme,
    WorkspaceRenderView, render_icon,
};
use std::collections::BTreeMap;
use std::rc::Rc;

/// Renders the collapsible Containers sidebar panel.
#[allow(clippy::too_many_arguments)]
pub fn render_containers_sidebar(
    config: &ContainersPluginConfig,
    snapshot: &DiscoverySnapshot,
    active_source: &DiscoverySource,
    pinned_source: Option<&DiscoverySource>,
    available_remote_sessions: &[RemoteSessionRef],
    kube_selection: &(Option<String>, Option<String>, bool),
    ui_state: &ContainersUiState,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> gpui::Stateful<gpui::Div> {
    let theme = view.theme;
    let ct = &theme.components;
    let glass = GlassTokens::from_theme(theme);
    let motion = view.effective_motion();
    let remote_ref = active_source.remote_ref();

    let query = ui_state.search.text().trim();
    let query_lower = query.to_ascii_lowercase();

    // Header row: title + refresh + close
    let refresh_sink = Rc::clone(sink);
    let close_sink = Rc::clone(sink);
    let header = div()
        .h(px(36.0))
        .w_full()
        .flex_shrink_0()
        .px(px(10.0))
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(6.0))
        .border_b_1()
        .border_color(glass.divider)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .min_w(px(0.0))
                .child(render_icon(IconName::Layers, ICON_TOOLBAR, theme.accent))
                .child(
                    div()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text)
                        .truncate()
                        .child(view.t("containers.sidebar.title").into_owned()),
                )
                .child(Badge::new(snapshot.total_items().to_string(), ct).tone(Tone::Neutral)),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.0))
                .child(
                    IconButton::new("containers-sidebar-refresh", IconName::RefreshCw, ct)
                        .variant(ButtonVariant::Ghost)
                        .size(ControlSize::Sm)
                        .icon_size(ICON_SM)
                        .disabled(snapshot.refreshing)
                        .tooltip(view.t("containers.tooltip.refresh").into_owned())
                        .motion(motion)
                        .on_click(move |window, cx| {
                            refresh_sink(
                                HostAction::plugin_message(PLUGIN_ID, ContainersUiMsg::RefreshNow),
                                window,
                                cx,
                            );
                        }),
                )
                .child(
                    IconButton::new("containers-sidebar-close", IconName::Close, ct)
                        .variant(ButtonVariant::Ghost)
                        .size(ControlSize::Sm)
                        .icon_size(ICON_SM)
                        .tooltip(view.t("containers.tooltip.close").into_owned())
                        .motion(motion)
                        .on_click(move |window, cx| {
                            close_sink(
                                HostAction::plugin_message(
                                    PLUGIN_ID,
                                    ContainersUiMsg::ToggleSidebar,
                                ),
                                window,
                                cx,
                            );
                        }),
                ),
        );

    // Search + runtime filter bar
    let focus_sink = Rc::clone(sink);
    let sel_sink = Rc::clone(sink);
    let clear_sink = Rc::clone(sink);
    let search_input = SearchInput::new(
        "containers-sidebar-search",
        ui_state.search.text().to_string(),
        IconName::Search,
        ct,
    )
    .selection(ui_state.search.selection_anchor(), ui_state.search.cursor())
    .placeholder(view.t("containers.sidebar.search_placeholder").into_owned())
    .clear_icon(IconName::Close)
    .clear_tooltip(view.t("containers.tooltip.clear").into_owned())
    .focused(ui_state.search_focused)
    .size(ControlSize::Sm)
    .motion(motion)
    .on_focus(move |window, cx| {
        focus_sink(
            HostAction::plugin_message(PLUGIN_ID, ContainersUiMsg::FocusSearch(true)),
            window,
            cx,
        );
    })
    .on_selection_change(move |anchor, cursor, window, cx| {
        sel_sink(
            HostAction::plugin_message(
                PLUGIN_ID,
                ContainersUiMsg::SetSearchSelection { anchor, cursor },
            ),
            window,
            cx,
        );
    })
    .on_clear(move |window, cx| {
        cx.stop_propagation();
        clear_sink(
            HostAction::plugin_message(PLUGIN_ID, ContainersUiMsg::ClearSearch),
            window,
            cx,
        );
    });

    let filter_chips = render_runtime_filter_chips(ui_state.runtime_filter, view, motion, sink);

    let show_source_switcher = config.remote_discovery_enabled
        && (!available_remote_sessions.is_empty() || active_source.is_remote());

    let mut controls_bar = div()
        .w_full()
        .flex_shrink_0()
        .px(px(8.0))
        .py(px(7.0))
        .flex()
        .flex_col()
        .gap(px(6.0))
        .border_b_1()
        .border_color(glass.divider)
        .child(search_input);

    if show_source_switcher {
        controls_bar = controls_bar.child(render_source_switcher(
            active_source,
            pinned_source,
            available_remote_sessions,
            config.follow_active_remote,
            view,
            motion,
            sink,
        ));
    }

    controls_bar = controls_bar.child(filter_chips);

    // Scrollable body
    let mut scroll = div()
        .id("containers-sidebar-scroll")
        .flex_1()
        .min_h(px(0.0))
        .w_full()
        .overflow_y_scroll()
        .py(px(8.0))
        .flex()
        .flex_col()
        .gap(px(12.0));

    if let Some(remote) = remote_ref {
        scroll = scroll.child(
            div()
                .px(px(10.0))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(5.0))
                .child(render_icon(IconName::Server, 12.0, theme.accent).flex_shrink_0())
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(10.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.accent)
                        .truncate()
                        .child(
                            view.t_args(
                                "containers.sidebar.remote_banner",
                                &[("host", remote.label.as_str())],
                            ),
                        ),
                ),
        );
    }

    if let Some(err) = snapshot.remote_error.as_deref() {
        scroll = scroll.child(
            div().px(px(8.0)).child(
                Banner::new("containers-remote-error", err.to_string(), ct)
                    .tone(Tone::Warning)
                    .motion(motion),
            ),
        );
    }

    if snapshot.refreshing {
        scroll = scroll.child(
            div()
                .px(px(10.0))
                .text_size(px(11.0))
                .text_color(theme.text_muted)
                .child(view.t("containers.sidebar.refreshing").into_owned()),
        );
    }

    let none_available =
        !snapshot.docker_available && !snapshot.podman_available && !snapshot.kubectl_available;

    if none_available && !snapshot.refreshing && snapshot.last_refreshed_epoch_secs.is_some() {
        let retry_sink = Rc::clone(sink);
        let (empty_title, empty_desc) = if let Some(remote) = remote_ref {
            (
                view.t("containers.sidebar.remote_empty_title").into_owned(),
                view.t_args(
                    "containers.sidebar.remote_empty_desc",
                    &[("host", remote.label.as_str())],
                ),
            )
        } else {
            (
                view.t("containers.sidebar.empty_title").into_owned(),
                view.t("containers.sidebar.empty_desc").into_owned(),
            )
        };
        scroll = scroll.child(
            div().px(px(10.0)).py(px(12.0)).child(
                EmptyState::new(empty_title, ct)
                    .description(empty_desc)
                    .icon(if remote_ref.is_some() {
                        IconName::Server
                    } else {
                        IconName::Layers
                    })
                    .motion(motion)
                    .action(
                        view.t("containers.settings.refresh_now").into_owned(),
                        move |window, cx| {
                            retry_sink(
                                HostAction::plugin_message(PLUGIN_ID, ContainersUiMsg::RefreshNow),
                                window,
                                cx,
                            );
                        },
                    ),
            ),
        );
    } else {
        let show_docker = matches!(
            ui_state.runtime_filter,
            ContainersRuntimeFilter::All | ContainersRuntimeFilter::Docker
        );
        let show_podman = matches!(
            ui_state.runtime_filter,
            ContainersRuntimeFilter::All | ContainersRuntimeFilter::Podman
        );
        let show_k8s = matches!(
            ui_state.runtime_filter,
            ContainersRuntimeFilter::All | ContainersRuntimeFilter::Kubernetes
        );

        let mut matched_any = false;

        if show_docker
            && (snapshot.docker_available
                || ui_state.runtime_filter == ContainersRuntimeFilter::Docker)
        {
            let filtered = filter_containers(
                &snapshot.docker_containers,
                &query_lower,
                config.show_stopped_containers,
            );
            if !filtered.is_empty() {
                matched_any = true;
            }
            scroll = scroll.child(render_runtime_section(
                ContainerRuntime::Docker,
                snapshot.docker_available,
                snapshot.docker_error.as_deref(),
                &filtered,
                config,
                remote_ref,
                view,
                theme,
                &glass,
                motion,
                sink,
            ));
        }

        if show_podman
            && (snapshot.podman_available
                || ui_state.runtime_filter == ContainersRuntimeFilter::Podman)
        {
            let filtered = filter_containers(
                &snapshot.podman_containers,
                &query_lower,
                config.show_stopped_containers,
            );
            if !filtered.is_empty() {
                matched_any = true;
            }
            scroll = scroll.child(render_runtime_section(
                ContainerRuntime::Podman,
                snapshot.podman_available,
                snapshot.podman_error.as_deref(),
                &filtered,
                config,
                remote_ref,
                view,
                theme,
                &glass,
                motion,
                sink,
            ));
        }

        if show_k8s
            && (snapshot.kubectl_available
                || ui_state.runtime_filter == ContainersRuntimeFilter::Kubernetes)
        {
            let filtered_pods = filter_pods(&snapshot.kube_pods, &query_lower);
            if !filtered_pods.is_empty() {
                matched_any = true;
            }
            scroll = scroll.child(render_kubernetes_section(
                snapshot,
                &filtered_pods,
                config,
                remote_ref,
                kube_selection,
                view,
                theme,
                &glass,
                motion,
                sink,
            ));
        }

        if !query.is_empty() && !matched_any {
            let msg = view.t_args("containers.sidebar.no_matches", &[("query", query)]);
            scroll = scroll.child(
                div()
                    .px(px(12.0))
                    .py(px(8.0))
                    .text_size(px(11.5))
                    .text_color(theme.text_muted)
                    .child(msg),
            );
        }
    }

    div()
        .id("containers-sidebar-root")
        .size_full()
        .flex()
        .flex_col()
        .child(header)
        .child(controls_bar)
        .child(scroll.smooth_scroll())
}

fn render_source_switcher(
    active_source: &DiscoverySource,
    pinned_source: Option<&DiscoverySource>,
    available_remotes: &[RemoteSessionRef],
    follow_active: bool,
    view: &WorkspaceRenderView<'_>,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let mut row = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(4.0));

    let local_active = !active_source.is_remote();
    let local_sink = Rc::clone(sink);
    row = row.child(
        Chip::new(
            "containers-source-local",
            view.t("containers.sidebar.source_local").into_owned(),
            ct,
        )
        .size(ControlSize::Xs)
        .active(local_active)
        .tone(if local_active {
            Tone::Accent
        } else {
            Tone::Neutral
        })
        .motion(motion)
        .on_click(move |window, cx| {
            local_sink(
                HostAction::plugin_message(
                    PLUGIN_ID,
                    ContainersUiMsg::SelectSource(DiscoverySource::Local),
                ),
                window,
                cx,
            );
        }),
    );

    for (idx, remote) in available_remotes.iter().enumerate() {
        let is_active = active_source.remote_session_id() == Some(remote.session_id);
        let target_src = DiscoverySource::Remote(remote.clone());
        let remote_sink = Rc::clone(sink);
        row = row.child(
            Chip::new(("containers-source-remote", idx), remote.label.clone(), ct)
                .size(ControlSize::Xs)
                .active(is_active)
                .tone(if is_active {
                    Tone::Accent
                } else {
                    Tone::Neutral
                })
                .motion(motion)
                .on_click(move |window, cx| {
                    remote_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            ContainersUiMsg::SelectSource(target_src.clone()),
                        ),
                        window,
                        cx,
                    );
                }),
        );
    }

    if pinned_source.is_some() && follow_active {
        let auto_sink = Rc::clone(sink);
        row = row.child(
            Chip::new(
                "containers-source-auto",
                view.t("containers.sidebar.source_auto").into_owned(),
                ct,
            )
            .size(ControlSize::Xs)
            .active(false)
            .tone(Tone::Neutral)
            .motion(motion)
            .on_click(move |window, cx| {
                auto_sink(
                    HostAction::plugin_message(PLUGIN_ID, ContainersUiMsg::FollowActiveSource),
                    window,
                    cx,
                );
            }),
        );
    }

    row.into_any_element()
}

fn render_runtime_filter_chips(
    active: ContainersRuntimeFilter,
    view: &WorkspaceRenderView<'_>,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let items = [
        (
            ContainersRuntimeFilter::All,
            "containers.sidebar.filter_all",
        ),
        (
            ContainersRuntimeFilter::Docker,
            "containers.sidebar.filter_docker",
        ),
        (
            ContainersRuntimeFilter::Podman,
            "containers.sidebar.filter_podman",
        ),
        (
            ContainersRuntimeFilter::Kubernetes,
            "containers.sidebar.filter_k8s",
        ),
    ];

    let mut row = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(4.0));

    for (idx, (filter, key)) in items.into_iter().enumerate() {
        let chip_sink = Rc::clone(sink);
        row = row.child(
            Chip::new(
                ("containers-filter-chip", idx),
                view.t(key).into_owned(),
                ct,
            )
            .size(ControlSize::Xs)
            .active(active == filter)
            .tone(if active == filter {
                Tone::Accent
            } else {
                Tone::Neutral
            })
            .motion(motion)
            .on_click(move |window, cx| {
                chip_sink(
                    HostAction::plugin_message(
                        PLUGIN_ID,
                        ContainersUiMsg::SetRuntimeFilter(filter),
                    ),
                    window,
                    cx,
                );
            }),
        );
    }

    row.into_any_element()
}

fn filter_containers<'a>(
    list: &'a [ContainerInfo],
    query_lower: &str,
    show_stopped: bool,
) -> Vec<&'a ContainerInfo> {
    list.iter()
        .filter(|c| show_stopped || c.state.is_running())
        .filter(|c| {
            query_lower.is_empty()
                || c.name.to_ascii_lowercase().contains(query_lower)
                || c.image.to_ascii_lowercase().contains(query_lower)
                || c.short_id.to_ascii_lowercase().contains(query_lower)
                || c.compose_project
                    .as_deref()
                    .is_some_and(|p| p.to_ascii_lowercase().contains(query_lower))
        })
        .collect()
}

fn filter_pods<'a>(pods: &'a [KubePodInfo], query_lower: &str) -> Vec<&'a KubePodInfo> {
    pods.iter()
        .filter(|p| {
            query_lower.is_empty()
                || p.pod.to_ascii_lowercase().contains(query_lower)
                || p.namespace.to_ascii_lowercase().contains(query_lower)
                || p.context.to_ascii_lowercase().contains(query_lower)
                || p.containers
                    .iter()
                    .any(|c| c.to_ascii_lowercase().contains(query_lower))
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn render_runtime_section(
    runtime: ContainerRuntime,
    available: bool,
    error: Option<&str>,
    containers: &[&ContainerInfo],
    config: &ContainersPluginConfig,
    remote_ref: Option<&RemoteSessionRef>,
    view: &WorkspaceRenderView<'_>,
    theme: &ResolvedTheme,
    glass: &GlassTokens,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &theme.components;
    let header_key = match runtime {
        ContainerRuntime::Docker => "containers.sidebar.section_docker",
        ContainerRuntime::Podman => "containers.sidebar.section_podman",
    };

    let mut sec = div().flex().flex_col().gap(px(4.0)).child(
        div().px(px(10.0)).child(
            SectionHeader::new(view.t(header_key).into_owned(), ct)
                .trailing(containers.len().to_string()),
        ),
    );

    if !available {
        let msg = if remote_ref.is_some() {
            view.t_args(
                "containers.sidebar.remote_not_installed",
                &[("cli", runtime.default_binary())],
            )
        } else {
            view.t_args(
                "containers.sidebar.not_installed",
                &[("cli", runtime.default_binary())],
            )
        };
        sec = sec.child(
            div()
                .px(px(12.0))
                .text_size(px(11.0))
                .text_color(theme.text_muted)
                .child(msg),
        );
        return sec.into_any_element();
    }

    if let Some(err) = error {
        let msg = view.t_args(
            "containers.sidebar.daemon_offline",
            &[("cli", runtime.display_name()), ("error", err)],
        );
        sec = sec.child(
            div().px(px(8.0)).child(
                Banner::new(("containers-err", runtime as usize), msg, ct)
                    .tone(Tone::Warning)
                    .motion(motion),
            ),
        );
        return sec.into_any_element();
    }

    if containers.is_empty() {
        sec = sec.child(
            div()
                .px(px(12.0))
                .text_size(px(11.0))
                .text_color(theme.text_muted)
                .child(view.t("containers.sidebar.no_containers").into_owned()),
        );
        return sec.into_any_element();
    }

    // Group containers by Compose project (None -> standalone)
    let mut grouped: BTreeMap<Option<&str>, Vec<&ContainerInfo>> = BTreeMap::new();
    for c in containers {
        grouped
            .entry(c.compose_project.as_deref())
            .or_default()
            .push(c);
    }

    let has_compose_groups = grouped.keys().any(Option::is_some);
    let mut row_idx = 0usize;
    for (project, items) in grouped {
        if has_compose_groups {
            let group_label = match project {
                Some(proj) => view.t_args("containers.sidebar.compose_group", &[("project", proj)]),
                None => view.t("containers.sidebar.ungrouped").into_owned(),
            };
            sec = sec.child(
                div()
                    .px(px(12.0))
                    .pt(px(2.0))
                    .text_size(px(10.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.text_muted)
                    .truncate()
                    .child(group_label),
            );
        }

        for container in items {
            sec = sec.child(render_container_row(
                container, row_idx, config, remote_ref, view, theme, glass, motion, sink,
            ));
            row_idx += 1;
        }
    }

    sec.into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_container_row(
    container: &ContainerInfo,
    row_idx: usize,
    config: &ContainersPluginConfig,
    remote_ref: Option<&RemoteSessionRef>,
    view: &WorkspaceRenderView<'_>,
    theme: &ResolvedTheme,
    glass: &GlassTokens,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &theme.components;
    let tone = container_state_tone(container.state);
    let state_label = view.t(container.state.i18n_key()).into_owned();

    let exec_target = container
        .to_target_spec_for_source(ContainerSessionMode::Exec, config, remote_ref)
        .to_session_target();
    let split_target = exec_target.clone();
    let logs_target = container
        .to_target_spec_for_source(ContainerSessionMode::Logs, config, remote_ref)
        .to_session_target();

    let exec_sink = Rc::clone(sink);
    let split_sink = Rc::clone(sink);
    let logs_sink = Rc::clone(sink);

    let mut actions = div()
        .flex_shrink_0()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(4.0))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());

    if container.state.is_running() {
        actions = actions
            .child(
                Button::new(
                    ("ctr-exec", row_idx),
                    view.t("containers.sidebar.action_exec").into_owned(),
                    ct,
                )
                .variant(ButtonVariant::Subtle)
                .size(ControlSize::Xs)
                .icon(IconName::Terminal)
                .tooltip(view.t("containers.tooltip.exec_shell").into_owned())
                .motion(motion)
                .on_click(move |window, cx| {
                    cx.stop_propagation();
                    exec_sink(HostAction::OpenTab(exec_target.clone()), window, cx);
                }),
            )
            .child(
                IconButton::new(("ctr-split", row_idx), IconName::SplitHorizontal, ct)
                    .variant(ButtonVariant::Ghost)
                    .box_size(20.0)
                    .icon_size(12.0)
                    .tooltip(view.t("containers.tooltip.exec_split").into_owned())
                    .motion(motion)
                    .on_click(move |window, cx| {
                        cx.stop_propagation();
                        split_sink(
                            HostAction::SplitActive {
                                direction: SplitDirection::Horizontal,
                                target: Some(split_target.clone()),
                            },
                            window,
                            cx,
                        );
                    }),
            );
    }

    actions = actions.child(
        Button::new(
            ("ctr-logs", row_idx),
            view.t("containers.sidebar.action_logs").into_owned(),
            ct,
        )
        .variant(ButtonVariant::Ghost)
        .size(ControlSize::Xs)
        .tooltip(view.t("containers.tooltip.stream_logs").into_owned())
        .motion(motion)
        .on_click(move |window, cx| {
            cx.stop_propagation();
            logs_sink(HostAction::OpenTab(logs_target.clone()), window, cx);
        }),
    );

    let subtitle = if container.image.is_empty() {
        container.short_id.clone()
    } else {
        format!("{} · {}", container.image, container.short_id)
    };

    div()
        .id(("container-card", row_idx))
        .mx(px(8.0))
        .px(px(8.0))
        .py(px(6.0))
        .rounded(px(ct.radius_sm))
        .bg(glass.control_bg)
        .border_1()
        .border_color(ct.border_subtle)
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(6.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .child(StatusDot::from_tone(tone, ct).size(6.5))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(12.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.text)
                                .truncate()
                                .child(container.display_name().to_string()),
                        ),
                )
                .child(Badge::new(state_label, ct).tone(tone)),
        )
        .child(
            div()
                .min_w_0()
                .text_size(px(10.5))
                .text_color(theme.text_muted)
                .truncate()
                .child(subtitle),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(6.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(10.0))
                        .text_color(theme.text_muted)
                        .truncate()
                        .child(if let Some(first_port) = container.ports.first() {
                            first_port.clone()
                        } else {
                            container.status.clone()
                        }),
                )
                .child(actions),
        )
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_kubernetes_section(
    snapshot: &DiscoverySnapshot,
    pods: &[&KubePodInfo],
    config: &ContainersPluginConfig,
    remote_ref: Option<&RemoteSessionRef>,
    kube_selection: &(Option<String>, Option<String>, bool),
    view: &WorkspaceRenderView<'_>,
    theme: &ResolvedTheme,
    glass: &GlassTokens,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &theme.components;
    let mut sec = div().flex().flex_col().gap(px(6.0)).child(
        div().px(px(10.0)).child(
            SectionHeader::new(view.t("containers.sidebar.section_k8s").into_owned(), ct)
                .trailing(pods.len().to_string()),
        ),
    );

    if !snapshot.kubectl_available {
        let msg = if remote_ref.is_some() {
            view.t_args(
                "containers.sidebar.remote_not_installed",
                &[("cli", "kubectl")],
            )
        } else {
            view.t_args("containers.sidebar.not_installed", &[("cli", "kubectl")])
        };
        sec = sec.child(
            div()
                .px(px(12.0))
                .text_size(px(11.0))
                .text_color(theme.text_muted)
                .child(msg),
        );
        return sec.into_any_element();
    }

    if snapshot.kube_contexts.is_empty() {
        if let Some(err) = snapshot.kubectl_error.as_deref() {
            let msg = view.t_args(
                "containers.sidebar.daemon_offline",
                &[("cli", "kubectl"), ("error", err)],
            );
            sec = sec.child(
                div().px(px(8.0)).child(
                    Banner::new("k8s-ctx-error", msg, ct)
                        .tone(Tone::Warning)
                        .motion(motion),
                ),
            );
        } else {
            sec = sec.child(
                div()
                    .px(px(12.0))
                    .text_size(px(11.0))
                    .text_color(theme.text_muted)
                    .child(view.t("containers.sidebar.no_contexts").into_owned()),
            );
        }
        return sec.into_any_element();
    }

    // Context switcher chips
    let active_ctx = snapshot.current_context.as_deref().unwrap_or("");
    let mut ctx_row = div()
        .px(px(8.0))
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(4.0));
    for (idx, ctx_item) in snapshot.kube_contexts.iter().enumerate() {
        let is_selected = ctx_item.name == active_ctx;
        let ctx_name = ctx_item.name.clone();
        let ctx_sink = Rc::clone(sink);
        ctx_row = ctx_row.child(
            Chip::new(("k8s-ctx-chip", idx), ctx_item.name.clone(), ct)
                .size(ControlSize::Xs)
                .active(is_selected)
                .tone(if is_selected {
                    Tone::Accent
                } else {
                    Tone::Neutral
                })
                .motion(motion)
                .on_click(move |window, cx| {
                    ctx_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            ContainersUiMsg::SelectKubeContext(ctx_name.clone()),
                        ),
                        window,
                        cx,
                    );
                }),
        );
    }
    sec = sec.child(ctx_row);

    // Namespace filter chips (All NS + discovered namespaces)
    let (_, selected_ns, all_namespaces) = kube_selection;
    let mut ns_row = div()
        .px(px(8.0))
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(4.0));
    let all_ns_sink = Rc::clone(sink);
    ns_row = ns_row.child(
        Chip::new(
            "k8s-ns-all",
            view.t("containers.sidebar.all_namespaces").into_owned(),
            ct,
        )
        .size(ControlSize::Xs)
        .active(*all_namespaces)
        .tone(if *all_namespaces {
            Tone::Accent
        } else {
            Tone::Neutral
        })
        .motion(motion)
        .on_click(move |window, cx| {
            all_ns_sink(
                HostAction::plugin_message(PLUGIN_ID, ContainersUiMsg::ToggleAllNamespaces),
                window,
                cx,
            );
        }),
    );
    for (idx, ns) in snapshot.kube_namespaces.iter().enumerate() {
        let selected = !*all_namespaces && selected_ns.as_deref() == Some(ns.as_str());
        let ns_clone = ns.clone();
        let ns_sink = Rc::clone(sink);
        ns_row = ns_row.child(
            Chip::new(("k8s-ns-chip", idx), ns.clone(), ct)
                .size(ControlSize::Xs)
                .active(selected)
                .tone(if selected {
                    Tone::Accent
                } else {
                    Tone::Neutral
                })
                .motion(motion)
                .on_click(move |window, cx| {
                    ns_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            ContainersUiMsg::SelectKubeNamespace(Some(ns_clone.clone())),
                        ),
                        window,
                        cx,
                    );
                }),
        );
    }
    sec = sec.child(ns_row);

    if let Some(err) = snapshot.kubectl_error.as_deref() {
        let msg = view.t_args(
            "containers.sidebar.daemon_offline",
            &[("cli", "kubectl"), ("error", err)],
        );
        sec = sec.child(
            div().px(px(8.0)).child(
                Banner::new("k8s-pods-error", msg, ct)
                    .tone(Tone::Warning)
                    .motion(motion),
            ),
        );
    }

    if pods.is_empty() {
        sec = sec.child(
            div()
                .px(px(12.0))
                .text_size(px(11.0))
                .text_color(theme.text_muted)
                .child(view.t("containers.sidebar.no_pods").into_owned()),
        );
        return sec.into_any_element();
    }

    for (idx, pod) in pods.iter().enumerate() {
        sec = sec.child(render_pod_card(
            pod, idx, config, remote_ref, view, theme, glass, motion, sink,
        ));
    }

    sec.into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_pod_card(
    pod: &KubePodInfo,
    pod_idx: usize,
    config: &ContainersPluginConfig,
    remote_ref: Option<&RemoteSessionRef>,
    view: &WorkspaceRenderView<'_>,
    theme: &ResolvedTheme,
    glass: &GlassTokens,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &theme.components;
    let tone = pod_phase_tone(pod.phase);
    let badge_text = format!("{} {}", view.t(pod.phase.i18n_key()), pod.ready);

    let mut card = div()
        .id(("k8s-pod-card", pod_idx))
        .mx(px(8.0))
        .px(px(8.0))
        .py(px(6.0))
        .rounded(px(ct.radius_sm))
        .bg(glass.control_bg)
        .border_1()
        .border_color(ct.border_subtle)
        .flex()
        .flex_col()
        .gap(px(5.0))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(6.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .child(StatusDot::from_tone(tone, ct).size(6.5))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(12.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.text)
                                .truncate()
                                .child(pod.pod.clone()),
                        ),
                )
                .child(Badge::new(badge_text, ct).tone(tone)),
        )
        .child(
            div()
                .min_w_0()
                .text_size(px(10.5))
                .text_color(theme.text_muted)
                .truncate()
                .child(match pod.node.as_deref() {
                    Some(node) => format!("{} · {node}", pod.namespace),
                    None => pod.namespace.clone(),
                }),
        );

    if pod.containers.len() <= 1 {
        let single_c = pod.containers.first().cloned();
        let exec_target = pod
            .to_target_spec_for_source(
                single_c.clone(),
                ContainerSessionMode::Exec,
                config,
                remote_ref,
            )
            .to_session_target();
        let logs_target = pod
            .to_target_spec_for_source(single_c, ContainerSessionMode::Logs, config, remote_ref)
            .to_session_target();
        let exec_sink = Rc::clone(sink);
        let logs_sink = Rc::clone(sink);
        card = card.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_end()
                .gap(px(4.0))
                .child(
                    Button::new(
                        ("pod-exec", pod_idx),
                        view.t("containers.sidebar.action_exec").into_owned(),
                        ct,
                    )
                    .variant(ButtonVariant::Subtle)
                    .size(ControlSize::Xs)
                    .icon(IconName::Terminal)
                    .motion(motion)
                    .on_click(move |window, cx| {
                        exec_sink(HostAction::OpenTab(exec_target.clone()), window, cx);
                    }),
                )
                .child(
                    Button::new(
                        ("pod-logs", pod_idx),
                        view.t("containers.sidebar.action_logs").into_owned(),
                        ct,
                    )
                    .variant(ButtonVariant::Ghost)
                    .size(ControlSize::Xs)
                    .motion(motion)
                    .on_click(move |window, cx| {
                        logs_sink(HostAction::OpenTab(logs_target.clone()), window, cx);
                    }),
                ),
        );
    } else {
        // Multi-container pod: explicit per-container Exec & Logs controls
        for (c_idx, cname) in pod.containers.iter().enumerate() {
            let exec_target = pod
                .to_target_spec_for_source(
                    Some(cname.clone()),
                    ContainerSessionMode::Exec,
                    config,
                    remote_ref,
                )
                .to_session_target();
            let logs_target = pod
                .to_target_spec_for_source(
                    Some(cname.clone()),
                    ContainerSessionMode::Logs,
                    config,
                    remote_ref,
                )
                .to_session_target();
            let exec_sink = Rc::clone(sink);
            let logs_sink = Rc::clone(sink);
            let elem_key = pod_idx * 32 + c_idx;
            card = card.child(
                div()
                    .pl(px(8.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(4.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(11.0))
                            .text_color(theme.text)
                            .truncate()
                            .child(cname.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(4.0))
                            .child(
                                Button::new(
                                    ("pod-c-exec", elem_key),
                                    view.t("containers.sidebar.action_exec").into_owned(),
                                    ct,
                                )
                                .variant(ButtonVariant::Subtle)
                                .size(ControlSize::Xs)
                                .motion(motion)
                                .on_click(move |window, cx| {
                                    exec_sink(HostAction::OpenTab(exec_target.clone()), window, cx);
                                }),
                            )
                            .child(
                                Button::new(
                                    ("pod-c-logs", elem_key),
                                    view.t("containers.sidebar.action_logs").into_owned(),
                                    ct,
                                )
                                .variant(ButtonVariant::Ghost)
                                .size(ControlSize::Xs)
                                .motion(motion)
                                .on_click(move |window, cx| {
                                    logs_sink(HostAction::OpenTab(logs_target.clone()), window, cx);
                                }),
                            ),
                    ),
            );
        }
    }

    card.into_any_element()
}

const fn container_state_tone(state: ContainerState) -> Tone {
    match state {
        ContainerState::Running => Tone::Success,
        ContainerState::Paused | ContainerState::Restarting => Tone::Warning,
        ContainerState::Dead => Tone::Danger,
        ContainerState::Created | ContainerState::Exited | ContainerState::Unknown => Tone::Neutral,
    }
}

const fn pod_phase_tone(phase: KubePodPhase) -> Tone {
    match phase {
        KubePodPhase::Running => Tone::Success,
        KubePodPhase::Pending => Tone::Warning,
        KubePodPhase::Failed => Tone::Danger,
        KubePodPhase::Succeeded | KubePodPhase::Unknown => Tone::Neutral,
    }
}
