//! Bilingual Docker, Podman & Kubernetes Containers sidebar panel.

use crate::actions::{ActionFeedback, ContainerAction, ManagedTarget};
use crate::discovery::DiscoverySnapshot;
use crate::i18n::ContainersKey;
use crate::model::{
    ContainerInfo, ContainerRuntime, ContainerSessionMode, ContainerState, ContainerTargetSpec,
    ContainersPluginConfig, DiscoverySource, KubePodInfo, KubePodPhase, RemoteSessionRef,
};
use crate::port_forward::{
    PortForwardEntry, parse_published_ports, render_active_port_forwards_panel,
};
use crate::ui_plugin::{ACTIONS, ContainersRuntimeFilter, ContainersUiMsg, ContainersUiState};
use gpui_kit::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    StatefulInteractiveElement, Styled, div, px,
};
use pawsh_core::{CoreKey, SessionId, SplitDirection};
use pawsh_plugin_api::HostAction;
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, Chip, ControlSize, EmptyState, IconButton, SearchInput,
    SectionHeader, StatusDot, Tone,
};
use pawsh_ui::motion::{MotionPolicy, SmoothScrollExt};
use pawsh_ui::ui_rem;
use pawsh_ui::{
    HostActionSink, ICON_SM, ICON_TOOLBAR, IconName, ResolvedTheme, WorkspaceRenderView,
    render_icon,
};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

/// Read-only management & port-forward state rendered inside the Containers sidebar.
pub struct SidebarActionContext<'a> {
    pub feedback: Option<&'a ActionFeedback>,
    pub in_flight_actions: &'a HashSet<String>,
    pub port_forwards: &'a [PortForwardEntry],
}

fn has_open_session_in_window<S: std::hash::BuildHasher>(
    spec: &ContainerTargetSpec,
    open_sessions: &HashMap<SessionId, ContainerTargetSpec, S>,
    view: &WorkspaceRenderView<'_>,
) -> bool {
    view.all_sessions.iter().any(|sess| {
        open_sessions
            .get(&sess.session_id)
            .is_some_and(|existing| existing.matches_session(spec))
    })
}

/// Renders the collapsible Containers sidebar panel.
#[allow(
    clippy::too_many_arguments,
    reason = "sidebar renderer accepts config, snapshot, source state, remote sessions, kube selection, open sessions, action context, UI state, view, and sink"
)]
pub fn render_containers_sidebar<S: std::hash::BuildHasher>(
    config: &ContainersPluginConfig,
    snapshot: &DiscoverySnapshot,
    active_source: &DiscoverySource,
    pinned_source: Option<&DiscoverySource>,
    available_remote_sessions: &[RemoteSessionRef],
    kube_selection: &(Option<String>, Option<String>, bool),
    open_sessions: &HashMap<SessionId, ContainerTargetSpec, S>,
    action_ctx: &SidebarActionContext<'_>,
    ui_state: &ContainersUiState,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    let theme = view.theme;
    let ct = &theme.components;
    let density = view.density();
    let motion = view.effective_motion();
    let remote_ref = active_source.remote_ref();

    let query = ui_state.search.text().trim();
    let query_lower = query.to_ascii_lowercase();

    // Header row: title + refresh + close
    let refresh_sink = Rc::clone(sink);
    let close_sink = Rc::clone(sink);
    let header = div()
        .h(ui_rem(density.sidebar_header_h))
        .w_full()
        .flex_shrink_0()
        .px(ui_rem(10.0))
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(ui_rem(6.0))
        .border_b_1()
        .border_color(theme.divider_hairline)
        .child(
            div()
                .flex_1()
                .flex()
                .flex_row()
                .items_center()
                .gap(ui_rem(6.0))
                .min_w(ui_rem(0.0))
                .child(render_icon(IconName::Layers, ICON_TOOLBAR, theme.accent))
                .child(
                    div()
                        .min_w(ui_rem(0.0))
                        .whitespace_nowrap()
                        .text_size(ui_rem(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text)
                        .truncate()
                        .child(view.msg(ContainersKey::SidebarTitle)),
                )
                .child(Badge::new(snapshot.total_items().to_string(), ct).tone(Tone::Neutral)),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(ui_rem(4.0))
                .child(
                    IconButton::new("containers-sidebar-refresh", IconName::RefreshCw, ct)
                        .variant(ButtonVariant::Ghost)
                        .size(ControlSize::Sm)
                        .icon_size(ICON_SM)
                        .disabled(snapshot.refreshing)
                        .tooltip(view.msg(ContainersKey::TooltipRefresh))
                        .motion(motion)
                        .on_click(move |window, cx| {
                            refresh_sink(ACTIONS.message(ContainersUiMsg::RefreshNow), window, cx);
                        }),
                )
                .child(
                    IconButton::new("containers-sidebar-close", IconName::Close, ct)
                        .variant(ButtonVariant::Ghost)
                        .size(ControlSize::Sm)
                        .icon_size(ICON_SM)
                        .tooltip(view.msg(CoreKey::CommonClose))
                        .motion(motion)
                        .on_click(move |window, cx| {
                            close_sink(ACTIONS.message(ContainersUiMsg::ToggleSidebar), window, cx);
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
    .placeholder(view.msg(ContainersKey::SidebarSearchPlaceholder))
    .clear_icon(IconName::Close)
    .clear_tooltip(view.msg(CoreKey::CommonClear))
    .focused(ui_state.search_focused)
    .size(ControlSize::Sm)
    .motion(motion)
    .on_focus(move |window, cx| {
        focus_sink(
            ACTIONS.message(ContainersUiMsg::FocusSearch(true)),
            window,
            cx,
        );
    })
    .on_selection_change(move |anchor, cursor, window, cx| {
        sel_sink(
            ACTIONS.message(ContainersUiMsg::SetSearchSelection { anchor, cursor }),
            window,
            cx,
        );
    })
    .on_clear(move |window, cx| {
        cx.stop_propagation();
        clear_sink(ACTIONS.message(ContainersUiMsg::ClearSearch), window, cx);
    });

    let filter_chips = render_runtime_filter_chips(
        ui_state.runtime_filter,
        snapshot.nerdctl_available,
        view,
        motion,
        sink,
    );

    let show_source_switcher = config.remote_discovery_enabled
        && (!available_remote_sessions.is_empty() || active_source.is_remote());

    let mut controls_bar = div()
        .w_full()
        .flex_shrink_0()
        .px(ui_rem(8.0))
        .py(ui_rem(7.0))
        .flex()
        .flex_col()
        .gap(ui_rem(6.0))
        .border_b_1()
        .border_color(theme.divider_hairline)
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

    if let Some(feedback) = action_ctx.feedback {
        let dismiss_sink = Rc::clone(sink);
        scroll = scroll.child(
            div().px(px(8.0)).child(
                Banner::new("containers-action-feedback", feedback.message.clone(), ct)
                    .tone(feedback.tone.into_ui_tone())
                    .dismiss(IconName::Close, move |w, cx| {
                        dismiss_sink(ACTIONS.message(ContainersUiMsg::DismissFeedback), w, cx);
                    })
                    .dismiss_tooltip(view.msg(CoreKey::CommonClose))
                    .motion(motion),
            ),
        );
    }

    if !action_ctx.port_forwards.is_empty() {
        scroll = scroll.child(render_active_port_forwards_panel(
            action_ctx.port_forwards,
            view,
            theme,
            motion,
            sink,
        ));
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

    let is_initial_load = snapshot.last_refreshed_epoch_secs.is_none();
    if snapshot.refreshing && is_initial_load {
        scroll = scroll.child(
            div()
                .px(px(10.0))
                .text_size(ui_rem(11.0))
                .text_color(theme.text_muted)
                .child(view.msg(ContainersKey::SidebarRefreshing)),
        );
    }

    let none_available = !snapshot.docker_available
        && !snapshot.podman_available
        && !snapshot.nerdctl_available
        && !snapshot.kubectl_available;

    if none_available && snapshot.last_refreshed_epoch_secs.is_some() {
        let retry_sink = Rc::clone(sink);
        let (empty_title, empty_desc) = if let Some(remote) = remote_ref {
            (
                view.msg(ContainersKey::SidebarRemoteEmptyTitle),
                view.fmt(ContainersKey::sidebar_remote_empty_desc(&remote.label)),
            )
        } else {
            (
                view.msg(ContainersKey::SidebarEmptyTitle),
                view.msg(ContainersKey::SidebarEmptyDesc),
            )
        };
        scroll = scroll.child(
            div().px(px(10.0)).py(px(12.0)).child(
                EmptyState::new(empty_title, ct)
                    .description(empty_desc)
                    .icon(if remote_ref.is_some() {
                        IconName::Server
                    } else {
                        IconName::Container
                    })
                    .motion(motion)
                    .action(
                        view.msg(ContainersKey::SettingsRefreshNow),
                        move |window, cx| {
                            retry_sink(ACTIONS.message(ContainersUiMsg::RefreshNow), window, cx);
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
        let show_nerdctl = matches!(
            ui_state.runtime_filter,
            ContainersRuntimeFilter::All | ContainersRuntimeFilter::Nerdctl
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
                active_source,
                open_sessions,
                action_ctx.in_flight_actions,
                view,
                theme,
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
                active_source,
                open_sessions,
                action_ctx.in_flight_actions,
                view,
                theme,
                motion,
                sink,
            ));
        }

        if show_nerdctl
            && (snapshot.nerdctl_available
                || ui_state.runtime_filter == ContainersRuntimeFilter::Nerdctl)
        {
            let filtered = filter_containers(
                &snapshot.nerdctl_containers,
                &query_lower,
                config.show_stopped_containers,
            );
            if !filtered.is_empty() {
                matched_any = true;
            }
            scroll = scroll.child(render_runtime_section(
                ContainerRuntime::Nerdctl,
                snapshot.nerdctl_available,
                snapshot.nerdctl_error.as_deref(),
                &filtered,
                config,
                active_source,
                open_sessions,
                action_ctx.in_flight_actions,
                view,
                theme,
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
                active_source,
                kube_selection,
                open_sessions,
                action_ctx,
                view,
                theme,
                motion,
                sink,
            ));
        }

        if !query.is_empty() && !matched_any {
            let msg = view.fmt(ContainersKey::sidebar_no_matches(query));
            scroll = scroll.child(
                div()
                    .px(px(12.0))
                    .py(px(8.0))
                    .text_size(ui_rem(11.5))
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
            view.msg(ContainersKey::SidebarSourceLocal),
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
                ACTIONS.message(ContainersUiMsg::SelectSource(DiscoverySource::Local)),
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
                .max_width(180.0)
                .active(is_active)
                .tone(if is_active {
                    Tone::Accent
                } else {
                    Tone::Neutral
                })
                .motion(motion)
                .on_click(move |window, cx| {
                    remote_sink(
                        ACTIONS.message(ContainersUiMsg::SelectSource(target_src.clone())),
                        window,
                        cx,
                    );
                }),
        );
    }

    if pinned_source.is_some() && follow_active {
        let auto_sink = Rc::clone(sink);
        row = row.child(
            Chip::new("containers-source-auto", view.msg(CoreKey::CommonAuto), ct)
                .size(ControlSize::Xs)
                .active(false)
                .tone(Tone::Neutral)
                .motion(motion)
                .on_click(move |window, cx| {
                    auto_sink(
                        ACTIONS.message(ContainersUiMsg::FollowActiveSource),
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
    nerdctl_available: bool,
    view: &WorkspaceRenderView<'_>,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let mut items = vec![
        (
            ContainersRuntimeFilter::All,
            ContainersKey::SidebarFilterAll,
        ),
        (
            ContainersRuntimeFilter::Docker,
            ContainersKey::SidebarFilterDocker,
        ),
        (
            ContainersRuntimeFilter::Podman,
            ContainersKey::SidebarFilterPodman,
        ),
    ];
    if nerdctl_available || active == ContainersRuntimeFilter::Nerdctl {
        items.push((
            ContainersRuntimeFilter::Nerdctl,
            ContainersKey::SidebarFilterNerdctl,
        ));
    }
    items.push((
        ContainersRuntimeFilter::Kubernetes,
        ContainersKey::SidebarFilterK8s,
    ));

    let mut row = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(4.0));

    for (idx, (filter, key)) in items.into_iter().enumerate() {
        let chip_sink = Rc::clone(sink);
        row = row.child(
            Chip::new(("containers-filter-chip", idx), view.msg(key), ct)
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
                        ACTIONS.message(ContainersUiMsg::SetRuntimeFilter(filter)),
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

#[allow(
    clippy::too_many_arguments,
    reason = "runtime section renderer accepts runtime metadata, error state, containers, config, active source, open sessions, in-flight actions, view, theme, motion, and sink"
)]
fn render_runtime_section<S: std::hash::BuildHasher>(
    runtime: ContainerRuntime,
    available: bool,
    error: Option<&str>,
    containers: &[&ContainerInfo],
    config: &ContainersPluginConfig,
    active_source: &DiscoverySource,
    open_sessions: &HashMap<SessionId, ContainerTargetSpec, S>,
    in_flight_actions: &HashSet<String>,
    view: &WorkspaceRenderView<'_>,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &theme.components;
    let remote_ref = active_source.remote_ref();
    let header_key = match runtime {
        ContainerRuntime::Docker => ContainersKey::SidebarSectionDocker,
        ContainerRuntime::Podman => ContainersKey::SidebarSectionPodman,
        ContainerRuntime::Nerdctl => ContainersKey::SidebarSectionNerdctl,
    };

    let mut sec = div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(div().px(px(10.0)).child(
            SectionHeader::new(view.msg(header_key), ct).trailing(containers.len().to_string()),
        ));

    if !available {
        let msg = if remote_ref.is_some() {
            view.fmt(ContainersKey::sidebar_remote_not_installed(
                runtime.default_binary(),
            ))
        } else {
            view.fmt(ContainersKey::sidebar_not_installed(
                runtime.default_binary(),
            ))
        };
        sec = sec.child(
            div()
                .px(px(12.0))
                .text_size(ui_rem(11.0))
                .text_color(theme.text_muted)
                .child(msg),
        );
        return sec.into_any_element();
    }

    if let Some(err) = error {
        let msg = view.fmt(ContainersKey::sidebar_daemon_offline(
            runtime.display_name(),
            err,
        ));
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
                .text_size(ui_rem(11.0))
                .text_color(theme.text_muted)
                .child(view.msg(ContainersKey::SidebarNoContainers)),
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
                Some(proj) => view.fmt(ContainersKey::sidebar_compose_group(proj)),
                None => view.msg(ContainersKey::SidebarUngrouped),
            };
            sec = sec.child(
                div()
                    .px(px(12.0))
                    .pt(px(2.0))
                    .text_size(ui_rem(10.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.text_muted)
                    .truncate()
                    .child(group_label),
            );
        }

        for container in items {
            sec = sec.child(render_container_row(
                container,
                row_idx,
                config,
                active_source,
                open_sessions,
                in_flight_actions,
                view,
                theme,
                motion,
                sink,
            ));
            row_idx += 1;
        }
    }

    sec.into_any_element()
}

#[allow(
    clippy::too_many_arguments,
    reason = "container row renderer accepts container info, index, config, active source, open sessions, in-flight actions, view, theme, motion, and sink"
)]
fn render_container_row<S: std::hash::BuildHasher>(
    container: &ContainerInfo,
    row_idx: usize,
    config: &ContainersPluginConfig,
    active_source: &DiscoverySource,
    open_sessions: &HashMap<SessionId, ContainerTargetSpec, S>,
    in_flight_actions: &HashSet<String>,
    view: &WorkspaceRenderView<'_>,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &theme.components;
    let tone = container_state_tone(container.state);
    let state_label = view.msg(container.state.message_key());
    let elem_id = (container.runtime as usize) * 10_000 + row_idx;
    let remote_ref = active_source.remote_ref();
    let target = ManagedTarget::from_container(container);
    let is_busy = in_flight_actions.contains(&target.unique_key(active_source));
    let published_ports = parse_published_ports(&container.ports);

    let exec_spec =
        container.to_target_spec_for_source(ContainerSessionMode::Exec, config, remote_ref);
    let split_target = exec_spec.to_session_target();
    let logs_spec =
        container.to_target_spec_for_source(ContainerSessionMode::Logs, config, remote_ref);
    let exec_open = has_open_session_in_window(&exec_spec, open_sessions, view);
    let logs_open = has_open_session_in_window(&logs_spec, open_sessions, view);

    let exec_sink = Rc::clone(sink);
    let split_sink = Rc::clone(sink);
    let logs_sink = Rc::clone(sink);

    let mut actions = div()
        .w_full()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(px(4.0))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());

    let mut primary_btns = div().flex().flex_row().items_center().gap(px(4.0));

    let split_enabled = view.is_plugin_active("pawsh.split_panes");

    if container.state.is_running() {
        primary_btns = primary_btns.child(
            Button::new(
                ("ctr-exec", elem_id),
                view.msg(ContainersKey::SidebarActionExec),
                ct,
            )
            .variant(ButtonVariant::Subtle)
            .size(ControlSize::Xs)
            .icon(IconName::Terminal)
            .selected(exec_open)
            .tooltip(view.msg(if exec_open {
                ContainersKey::TooltipSwitchExecShell
            } else {
                ContainersKey::TooltipExecShell
            }))
            .motion(motion)
            .on_click(move |window, cx| {
                cx.stop_propagation();
                exec_sink(
                    ACTIONS.message(ContainersUiMsg::OpenOrFocusTarget(exec_spec.clone())),
                    window,
                    cx,
                );
            }),
        );
        if split_enabled {
            primary_btns = primary_btns.child(
                IconButton::new(("ctr-split", elem_id), IconName::SplitHorizontal, ct)
                    .variant(ButtonVariant::Ghost)
                    .box_size(20.0)
                    .icon_size(12.0)
                    .tooltip(view.msg(ContainersKey::TooltipExecSplit))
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
    }

    primary_btns = primary_btns.child(
        Button::new(
            ("ctr-logs", elem_id),
            view.msg(ContainersKey::SidebarActionLogs),
            ct,
        )
        .variant(ButtonVariant::Ghost)
        .size(ControlSize::Xs)
        .selected(logs_open)
        .tooltip(view.msg(if logs_open {
            ContainersKey::TooltipSwitchLogs
        } else {
            ContainersKey::TooltipStreamLogs
        }))
        .motion(motion)
        .on_click(move |window, cx| {
            cx.stop_propagation();
            logs_sink(
                ACTIONS.message(ContainersUiMsg::OpenOrFocusTarget(logs_spec.clone())),
                window,
                cx,
            );
        }),
    );

    let mut mgmt_btns = div().flex().flex_row().items_center().gap(px(2.0));

    if container.state.is_running() {
        let stop_sink = Rc::clone(sink);
        let stop_target = target.clone();
        let stop_source = active_source.clone();
        let restart_sink = Rc::clone(sink);
        let restart_target = target.clone();
        let restart_source = active_source.clone();

        mgmt_btns = mgmt_btns
            .child(
                IconButton::new(("ctr-stop", elem_id), IconName::Square, ct)
                    .variant(ButtonVariant::Ghost)
                    .box_size(20.0)
                    .icon_size(12.0)
                    .disabled(is_busy)
                    .tooltip(view.msg(ContainersKey::ActionStop))
                    .motion(motion)
                    .on_click(move |w, cx| {
                        cx.stop_propagation();
                        stop_sink(
                            ACTIONS.message(ContainersUiMsg::ExecuteAction {
                                target: stop_target.clone(),
                                action: ContainerAction::Stop,
                                source: stop_source.clone(),
                            }),
                            w,
                            cx,
                        );
                    }),
            )
            .child(
                IconButton::new(("ctr-restart", elem_id), IconName::RotateCcw, ct)
                    .variant(ButtonVariant::Ghost)
                    .box_size(20.0)
                    .icon_size(12.0)
                    .disabled(is_busy)
                    .tooltip(view.msg(ContainersKey::ActionRestart))
                    .motion(motion)
                    .on_click(move |w, cx| {
                        cx.stop_propagation();
                        restart_sink(
                            ACTIONS.message(ContainersUiMsg::ExecuteAction {
                                target: restart_target.clone(),
                                action: ContainerAction::Restart,
                                source: restart_source.clone(),
                            }),
                            w,
                            cx,
                        );
                    }),
            );
    } else {
        let start_sink = Rc::clone(sink);
        let start_target = target.clone();
        let start_source = active_source.clone();
        mgmt_btns = mgmt_btns.child(
            IconButton::new(("ctr-start", elem_id), IconName::Play, ct)
                .variant(ButtonVariant::Ghost)
                .box_size(20.0)
                .icon_size(12.0)
                .disabled(is_busy)
                .tooltip(view.msg(ContainersKey::ActionStart))
                .motion(motion)
                .on_click(move |w, cx| {
                    cx.stop_propagation();
                    start_sink(
                        ACTIONS.message(ContainersUiMsg::ExecuteAction {
                            target: start_target.clone(),
                            action: ContainerAction::Start,
                            source: start_source.clone(),
                        }),
                        w,
                        cx,
                    );
                }),
        );
    }

    let stats_sink = Rc::clone(sink);
    let stats_target = target.clone();
    let stats_source = active_source.clone();
    let inspect_sink = Rc::clone(sink);
    let inspect_target = target.clone();
    let inspect_source = active_source.clone();
    let rm_sink = Rc::clone(sink);
    let rm_target = target.clone();
    let rm_source = active_source.clone();

    mgmt_btns = mgmt_btns
        .child(
            IconButton::new(("ctr-stats", elem_id), IconName::Activity, ct)
                .variant(ButtonVariant::Ghost)
                .box_size(20.0)
                .icon_size(12.0)
                .tooltip(view.msg(ContainersKey::ActionStats))
                .motion(motion)
                .on_click(move |w, cx| {
                    cx.stop_propagation();
                    stats_sink(
                        ACTIONS.message(ContainersUiMsg::OpenStats {
                            target: stats_target.clone(),
                            source: stats_source.clone(),
                        }),
                        w,
                        cx,
                    );
                }),
        )
        .child(
            IconButton::new(("ctr-inspect", elem_id), IconName::Info, ct)
                .variant(ButtonVariant::Ghost)
                .box_size(20.0)
                .icon_size(12.0)
                .tooltip(view.msg(ContainersKey::ActionInspect))
                .motion(motion)
                .on_click(move |w, cx| {
                    cx.stop_propagation();
                    inspect_sink(
                        ACTIONS.message(ContainersUiMsg::OpenInspect {
                            target: inspect_target.clone(),
                            source: inspect_source.clone(),
                        }),
                        w,
                        cx,
                    );
                }),
        );

    if !published_ports.is_empty() {
        let ports_sink = Rc::clone(sink);
        let ports_target = target.clone();
        let ports_source = active_source.clone();
        let ports_list = published_ports.clone();
        mgmt_btns = mgmt_btns.child(
            IconButton::new(("ctr-ports", elem_id), IconName::Globe, ct)
                .variant(ButtonVariant::Ghost)
                .box_size(20.0)
                .icon_size(12.0)
                .tooltip(view.msg(ContainersKey::ActionPorts))
                .motion(motion)
                .on_click(move |w, cx| {
                    cx.stop_propagation();
                    ports_sink(
                        ACTIONS.message(ContainersUiMsg::OpenPortsModal {
                            target: ports_target.clone(),
                            source: ports_source.clone(),
                            published_ports: ports_list.clone(),
                        }),
                        w,
                        cx,
                    );
                }),
        );
    }

    mgmt_btns = mgmt_btns.child(
        IconButton::new(("ctr-remove", elem_id), IconName::Trash, ct)
            .variant(ButtonVariant::Ghost)
            .box_size(20.0)
            .icon_size(12.0)
            .disabled(is_busy)
            .tooltip(view.msg(ContainersKey::ActionRemove))
            .motion(motion)
            .on_click(move |w, cx| {
                cx.stop_propagation();
                rm_sink(
                    ACTIONS.message(ContainersUiMsg::PromptRemove {
                        target: rm_target.clone(),
                        source: rm_source.clone(),
                    }),
                    w,
                    cx,
                );
            }),
    );

    actions = actions.child(primary_btns).child(mgmt_btns);

    let subtitle = if container.image.is_empty() {
        container.short_id.clone()
    } else {
        format!("{} · {}", container.image, container.short_id)
    };

    let mut card = div()
        .id(("container-card", elem_id))
        .mx(ui_rem(8.0))
        .px(ui_rem(8.0))
        .py(ui_rem(view.density().sidebar_row_py))
        .rounded(ui_rem(ct.radius_sm))
        .bg(theme.control_bg)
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
                                .text_size(ui_rem(12.0))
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
                .text_size(ui_rem(10.5))
                .text_color(theme.text_muted)
                .truncate()
                .child(subtitle),
        );

    if let Some(first_port) = published_ports.first() {
        let port_label = if published_ports.len() > 1 {
            format!(
                "{} (+{})",
                first_port.compact_label(),
                published_ports.len() - 1
            )
        } else {
            first_port.compact_label()
        };
        let chip_sink = Rc::clone(sink);
        let chip_target = target;
        let chip_source = active_source.clone();
        let chip_ports = published_ports.clone();
        let copy_sink = Rc::clone(sink);
        let copy_url = first_port.browser_url();
        let open_sink = Rc::clone(sink);
        let open_url = first_port.browser_url();

        let mut port_row = div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(4.0))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                Chip::new(("ctr-port-chip", elem_id), port_label, ct)
                    .size(ControlSize::Xs)
                    .tone(Tone::Accent)
                    .motion(motion)
                    .on_click(move |w, cx| {
                        cx.stop_propagation();
                        chip_sink(
                            ACTIONS.message(ContainersUiMsg::OpenPortsModal {
                                target: chip_target.clone(),
                                source: chip_source.clone(),
                                published_ports: chip_ports.clone(),
                            }),
                            w,
                            cx,
                        );
                    }),
            );
        let mut quick_port_btns = div().flex().flex_row().items_center().gap(px(2.0)).child(
            IconButton::new(("ctr-port-copy", elem_id), IconName::Copy, ct)
                .variant(ButtonVariant::Ghost)
                .box_size(18.0)
                .icon_size(11.0)
                .tooltip(view.msg(ContainersKey::ActionCopyUrl))
                .motion(motion)
                .on_click(move |w, cx| {
                    cx.stop_propagation();
                    copy_sink(
                        ACTIONS.message(ContainersUiMsg::CopyText {
                            text: copy_url.clone(),
                            label: copy_url.clone(),
                        }),
                        w,
                        cx,
                    );
                }),
        );
        if first_port.is_tcp() {
            quick_port_btns = quick_port_btns.child(
                IconButton::new(("ctr-port-open-quick", elem_id), IconName::ExternalLink, ct)
                    .variant(ButtonVariant::Ghost)
                    .box_size(18.0)
                    .icon_size(11.0)
                    .tooltip(view.msg(ContainersKey::ActionOpenBrowser))
                    .motion(motion)
                    .on_click(move |w, cx| {
                        cx.stop_propagation();
                        open_sink(
                            ACTIONS.message(ContainersUiMsg::OpenExternalUrl(open_url.clone())),
                            w,
                            cx,
                        );
                    }),
            );
        }
        port_row = port_row.child(quick_port_btns);
        card = card.child(port_row);
    } else if !container.status.is_empty() {
        card = card.child(
            div()
                .min_w_0()
                .text_size(ui_rem(10.0))
                .text_color(theme.text_muted)
                .truncate()
                .child(container.status.clone()),
        );
    }

    card.child(actions).into_any_element()
}

#[allow(
    clippy::too_many_arguments,
    reason = "Kubernetes section renderer accepts snapshot, pods, config, active source, selection, open sessions, action context, view, theme, motion, and sink"
)]
fn render_kubernetes_section<S: std::hash::BuildHasher>(
    snapshot: &DiscoverySnapshot,
    pods: &[&KubePodInfo],
    config: &ContainersPluginConfig,
    active_source: &DiscoverySource,
    kube_selection: &(Option<String>, Option<String>, bool),
    open_sessions: &HashMap<SessionId, ContainerTargetSpec, S>,
    action_ctx: &SidebarActionContext<'_>,
    view: &WorkspaceRenderView<'_>,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &theme.components;
    let remote_ref = active_source.remote_ref();
    let mut sec = div().flex().flex_col().gap(px(6.0)).child(
        div().px(px(10.0)).child(
            SectionHeader::new(view.msg(ContainersKey::SidebarSectionK8s), ct)
                .trailing(pods.len().to_string()),
        ),
    );

    if !snapshot.kubectl_available {
        let msg = if remote_ref.is_some() {
            view.fmt(ContainersKey::sidebar_remote_not_installed("kubectl"))
        } else {
            view.fmt(ContainersKey::sidebar_not_installed("kubectl"))
        };
        sec = sec.child(
            div()
                .px(px(12.0))
                .text_size(ui_rem(11.0))
                .text_color(theme.text_muted)
                .child(msg),
        );
        return sec.into_any_element();
    }

    if snapshot.kube_contexts.is_empty() {
        if let Some(err) = snapshot.kubectl_error.as_deref() {
            let msg = view.fmt(ContainersKey::sidebar_daemon_offline("kubectl", err));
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
                    .text_size(ui_rem(11.0))
                    .text_color(theme.text_muted)
                    .child(view.msg(ContainersKey::SidebarNoContexts)),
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
                .max_width(180.0)
                .active(is_selected)
                .tone(if is_selected {
                    Tone::Accent
                } else {
                    Tone::Neutral
                })
                .motion(motion)
                .on_click(move |window, cx| {
                    ctx_sink(
                        ACTIONS.message(ContainersUiMsg::SelectKubeContext(ctx_name.clone())),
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
            view.msg(ContainersKey::SidebarAllNamespaces),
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
                ACTIONS.message(ContainersUiMsg::ToggleAllNamespaces),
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
                .max_width(180.0)
                .active(selected)
                .tone(if selected {
                    Tone::Accent
                } else {
                    Tone::Neutral
                })
                .motion(motion)
                .on_click(move |window, cx| {
                    ns_sink(
                        ACTIONS
                            .message(ContainersUiMsg::SelectKubeNamespace(Some(ns_clone.clone()))),
                        window,
                        cx,
                    );
                }),
        );
    }
    sec = sec.child(ns_row);

    if let Some(err) = snapshot.kubectl_error.as_deref() {
        let msg = view.fmt(ContainersKey::sidebar_daemon_offline("kubectl", err));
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
                .text_size(ui_rem(11.0))
                .text_color(theme.text_muted)
                .child(view.msg(ContainersKey::SidebarNoPods)),
        );
        return sec.into_any_element();
    }

    for (idx, pod) in pods.iter().enumerate() {
        sec = sec.child(render_pod_card(
            pod,
            idx,
            config,
            active_source,
            open_sessions,
            action_ctx,
            view,
            theme,
            motion,
            sink,
        ));
    }

    sec.into_any_element()
}

#[allow(
    clippy::too_many_arguments,
    reason = "pod card renderer accepts pod info, index, config, active source, open sessions, action context, view, theme, motion, and sink"
)]
fn render_pod_card<S: std::hash::BuildHasher>(
    pod: &KubePodInfo,
    pod_idx: usize,
    config: &ContainersPluginConfig,
    active_source: &DiscoverySource,
    open_sessions: &HashMap<SessionId, ContainerTargetSpec, S>,
    action_ctx: &SidebarActionContext<'_>,
    view: &WorkspaceRenderView<'_>,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &theme.components;
    let tone = pod_phase_tone(pod.phase);
    let badge_text = format!("{} {}", view.msg(pod.phase.message_key()), pod.ready);
    let remote_ref = active_source.remote_ref();
    let target = ManagedTarget::from_pod(pod);
    let is_busy = action_ctx
        .in_flight_actions
        .contains(&target.unique_key(active_source));
    let pod_ctx = (!pod.context.trim().is_empty()).then_some(pod.context.as_str());
    let active_pf_count = action_ctx
        .port_forwards
        .iter()
        .filter(|pf| {
            pf.state.is_running()
                && pf.context.as_deref() == pod_ctx
                && pf.namespace == pod.namespace
                && pf.pod == pod.pod
        })
        .count();

    let pf_sink = Rc::clone(sink);
    let pf_target = target.clone();
    let pf_source = active_source.clone();
    let stats_sink = Rc::clone(sink);
    let stats_target = target.clone();
    let stats_source = active_source.clone();
    let inspect_sink = Rc::clone(sink);
    let inspect_target = target.clone();
    let inspect_source = active_source.clone();
    let del_sink = Rc::clone(sink);
    let del_target = target;
    let del_source = active_source.clone();

    let pod_mgmt_btns = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(2.0))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(
            IconButton::new(("pod-pf", pod_idx), IconName::Route, ct)
                .variant(ButtonVariant::Ghost)
                .box_size(20.0)
                .icon_size(12.0)
                .active(active_pf_count > 0)
                .tooltip(view.msg(ContainersKey::ActionPortForward))
                .motion(motion)
                .on_click(move |w, cx| {
                    cx.stop_propagation();
                    pf_sink(
                        ACTIONS.message(ContainersUiMsg::OpenPortsModal {
                            target: pf_target.clone(),
                            source: pf_source.clone(),
                            published_ports: Vec::new(),
                        }),
                        w,
                        cx,
                    );
                }),
        )
        .child(
            IconButton::new(("pod-stats", pod_idx), IconName::Activity, ct)
                .variant(ButtonVariant::Ghost)
                .box_size(20.0)
                .icon_size(12.0)
                .tooltip(view.msg(ContainersKey::ActionStats))
                .motion(motion)
                .on_click(move |w, cx| {
                    cx.stop_propagation();
                    stats_sink(
                        ACTIONS.message(ContainersUiMsg::OpenStats {
                            target: stats_target.clone(),
                            source: stats_source.clone(),
                        }),
                        w,
                        cx,
                    );
                }),
        )
        .child(
            IconButton::new(("pod-inspect", pod_idx), IconName::Info, ct)
                .variant(ButtonVariant::Ghost)
                .box_size(20.0)
                .icon_size(12.0)
                .tooltip(view.msg(ContainersKey::ActionInspect))
                .motion(motion)
                .on_click(move |w, cx| {
                    cx.stop_propagation();
                    inspect_sink(
                        ACTIONS.message(ContainersUiMsg::OpenInspect {
                            target: inspect_target.clone(),
                            source: inspect_source.clone(),
                        }),
                        w,
                        cx,
                    );
                }),
        )
        .child(
            IconButton::new(("pod-delete", pod_idx), IconName::Trash, ct)
                .variant(ButtonVariant::Ghost)
                .box_size(20.0)
                .icon_size(12.0)
                .disabled(is_busy)
                .tooltip(view.msg(ContainersKey::ActionDeletePod))
                .motion(motion)
                .on_click(move |w, cx| {
                    cx.stop_propagation();
                    del_sink(
                        ACTIONS.message(ContainersUiMsg::PromptRemove {
                            target: del_target.clone(),
                            source: del_source.clone(),
                        }),
                        w,
                        cx,
                    );
                }),
        );

    let mut badges_row = div()
        .flex_shrink_0()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(4.0));
    if active_pf_count > 0 {
        badges_row = badges_row.child(
            Badge::new(format!("{active_pf_count}"), ct)
                .tone(Tone::Accent)
                .icon(IconName::Route)
                .size(ControlSize::Xs),
        );
    }
    badges_row = badges_row.child(Badge::new(badge_text, ct).tone(tone));

    let mut card = div()
        .id(("k8s-pod-card", pod_idx))
        .mx(ui_rem(8.0))
        .px(ui_rem(8.0))
        .py(ui_rem(view.density().sidebar_row_py))
        .rounded(ui_rem(ct.radius_sm))
        .bg(theme.control_bg)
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
                                .text_size(ui_rem(12.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.text)
                                .truncate()
                                .child(pod.pod.clone()),
                        ),
                )
                .child(badges_row),
        )
        .child(
            div()
                .min_w_0()
                .text_size(ui_rem(10.5))
                .text_color(theme.text_muted)
                .truncate()
                .child(match pod.node.as_deref() {
                    Some(node) => format!("{} · {node}", pod.namespace),
                    None => pod.namespace.clone(),
                }),
        );

    if pod.containers.len() <= 1 {
        let single_c = pod.containers.first().cloned();
        let exec_spec = pod.to_target_spec_for_source(
            single_c.clone(),
            ContainerSessionMode::Exec,
            config,
            remote_ref,
        );
        let logs_spec =
            pod.to_target_spec_for_source(single_c, ContainerSessionMode::Logs, config, remote_ref);
        let exec_open = has_open_session_in_window(&exec_spec, open_sessions, view);
        let logs_open = has_open_session_in_window(&logs_spec, open_sessions, view);
        let exec_sink = Rc::clone(sink);
        let logs_sink = Rc::clone(sink);
        card = card.child(
            div()
                .w_full()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(4.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(4.0))
                        .child(
                            Button::new(
                                ("pod-exec", pod_idx),
                                view.msg(ContainersKey::SidebarActionExec),
                                ct,
                            )
                            .variant(ButtonVariant::Subtle)
                            .size(ControlSize::Xs)
                            .icon(IconName::Terminal)
                            .selected(exec_open)
                            .tooltip(view.msg(if exec_open {
                                ContainersKey::TooltipSwitchExecShell
                            } else {
                                ContainersKey::TooltipExecShell
                            }))
                            .motion(motion)
                            .on_click(move |window, cx| {
                                exec_sink(
                                    ACTIONS.message(ContainersUiMsg::OpenOrFocusTarget(
                                        exec_spec.clone(),
                                    )),
                                    window,
                                    cx,
                                );
                            }),
                        )
                        .child(
                            Button::new(
                                ("pod-logs", pod_idx),
                                view.msg(ContainersKey::SidebarActionLogs),
                                ct,
                            )
                            .variant(ButtonVariant::Ghost)
                            .size(ControlSize::Xs)
                            .selected(logs_open)
                            .tooltip(view.msg(if logs_open {
                                ContainersKey::TooltipSwitchLogs
                            } else {
                                ContainersKey::TooltipStreamLogs
                            }))
                            .motion(motion)
                            .on_click(move |window, cx| {
                                logs_sink(
                                    ACTIONS.message(ContainersUiMsg::OpenOrFocusTarget(
                                        logs_spec.clone(),
                                    )),
                                    window,
                                    cx,
                                );
                            }),
                        ),
                )
                .child(pod_mgmt_btns),
        );
    } else {
        card = card.child(
            div()
                .w_full()
                .flex()
                .flex_row()
                .items_center()
                .justify_end()
                .child(pod_mgmt_btns),
        );
        // Multi-container pod: explicit per-container Exec & Logs controls
        for (c_idx, cname) in pod.containers.iter().enumerate() {
            let exec_spec = pod.to_target_spec_for_source(
                Some(cname.clone()),
                ContainerSessionMode::Exec,
                config,
                remote_ref,
            );
            let logs_spec = pod.to_target_spec_for_source(
                Some(cname.clone()),
                ContainerSessionMode::Logs,
                config,
                remote_ref,
            );
            let exec_open = has_open_session_in_window(&exec_spec, open_sessions, view);
            let logs_open = has_open_session_in_window(&logs_spec, open_sessions, view);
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
                            .text_size(ui_rem(11.0))
                            .text_color(theme.text)
                            .truncate()
                            .child(cname.clone()),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(ui_rem(4.0))
                            .child(
                                Button::new(
                                    ("pod-c-exec", elem_key),
                                    view.msg(ContainersKey::SidebarActionExec),
                                    ct,
                                )
                                .variant(ButtonVariant::Subtle)
                                .size(ControlSize::Xs)
                                .selected(exec_open)
                                .tooltip(view.msg(if exec_open {
                                    ContainersKey::TooltipSwitchExecShell
                                } else {
                                    ContainersKey::TooltipExecShell
                                }))
                                .motion(motion)
                                .on_click(move |window, cx| {
                                    exec_sink(
                                        ACTIONS.message(ContainersUiMsg::OpenOrFocusTarget(
                                            exec_spec.clone(),
                                        )),
                                        window,
                                        cx,
                                    );
                                }),
                            )
                            .child(
                                Button::new(
                                    ("pod-c-logs", elem_key),
                                    view.msg(ContainersKey::SidebarActionLogs),
                                    ct,
                                )
                                .variant(ButtonVariant::Ghost)
                                .size(ControlSize::Xs)
                                .selected(logs_open)
                                .tooltip(view.msg(if logs_open {
                                    ContainersKey::TooltipSwitchLogs
                                } else {
                                    ContainersKey::TooltipStreamLogs
                                }))
                                .motion(motion)
                                .on_click(move |window, cx| {
                                    logs_sink(
                                        ACTIONS.message(ContainersUiMsg::OpenOrFocusTarget(
                                            logs_spec.clone(),
                                        )),
                                        window,
                                        cx,
                                    );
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
