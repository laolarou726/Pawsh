//! GPUI 0.3 [`UiPlugin`] implementation for `"pawsh.containers"`.

use crate::plugin::{ContainersSharedState, containers_capabilities, spawn_background_discovery};
use crate::settings_tab::render_containers_settings_tab;
use crate::sidebar::render_containers_sidebar;
use crate::{CMD_REFRESH, CMD_TOGGLE_SIDEBAR, PLUGIN_ID, TAB_CONTAINERS};
use gpui::{
    AnyElement, App, InteractiveElement, IntoElement, Keystroke, MouseButton, ParentElement,
    Styled, Task, Window, div,
};
use parking_lot::RwLock;
use pawsh_core::PluginId;
use pawsh_plugin_api::{
    CommandId, HostAction, PluginCapabilities, SettingsTabDescriptor, TitlebarSlot,
};
use pawsh_ui::components::{
    ButtonVariant, DrawerContainer, DrawerDock, IconButton, TextEditOutcome, TextEditState,
};
use pawsh_ui::motion::{MotionPolicy, PresenceController, SpringPreset};
use pawsh_ui::{
    HostActionSink, ICON_TOOLBAR, IconName, SidebarRenderOutput, UiPlugin, WorkspaceRenderView,
};
use std::any::Any;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

/// Active runtime filter tab inside the Containers sidebar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ContainersRuntimeFilter {
    #[default]
    All,
    Docker,
    Podman,
    Kubernetes,
}

/// Plugin-private UI mutation messages dispatched via [`HostAction::PluginMessage`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ContainersUiMsg {
    ToggleSidebar,
    RefreshNow,
    SetRuntimeFilter(ContainersRuntimeFilter),
    FocusSearch(bool),
    SetSearchSelection {
        anchor: Option<usize>,
        cursor: usize,
    },
    ClearSearch,
    SelectKubeContext(String),
    SelectKubeNamespace(Option<String>),
    ToggleAllNamespaces,
    SetDefaultShell(String),
    SetDefaultLogTail(u32),
    ToggleLogTimestamps,
    SetAutoRefreshSecs(u64),
    ToggleShowStopped,
}

/// Foreground GPUI state for the Containers sidebar.
#[derive(Clone, Debug, Default)]
pub struct ContainersUiState {
    pub search: TextEditState,
    pub search_focused: bool,
    pub runtime_filter: ContainersRuntimeFilter,
}

/// GPUI 0.3 [`UiPlugin`] companion to [`crate::ContainersPlugin`].
pub struct ContainersUiPlugin {
    shared: Arc<RwLock<ContainersSharedState>>,
    ui_state: ContainersUiState,
    sidebar_presence: PresenceController,
    poll_task: Option<Task<()>>,
    pending_refresh: bool,
}

impl ContainersUiPlugin {
    pub fn new(shared: Arc<RwLock<ContainersSharedState>>) -> Self {
        let initially_open = shared.read().config.sidebar_open;
        Self {
            shared,
            ui_state: ContainersUiState::default(),
            sidebar_presence: PresenceController::new(initially_open, &MotionPolicy::instant())
                .with_spring(SpringPreset::Smooth),
            poll_task: None,
            pending_refresh: false,
        }
    }

    pub fn ui_state(&self) -> &ContainersUiState {
        &self.ui_state
    }

    fn save_config_action(&self) -> HostAction {
        let cfg = self.shared.read().config.to_toml();
        HostAction::SavePluginConfig {
            plugin_id: PluginId::from(PLUGIN_ID),
            config: cfg,
        }
    }

    /// Pure message processor callable from both GPUI `handle_message` and headless unit tests.
    pub fn process_message(&mut self, msg: ContainersUiMsg) -> Vec<HostAction> {
        match msg {
            ContainersUiMsg::ToggleSidebar => {
                let opening = {
                    let mut st = self.shared.write();
                    st.config.sidebar_open = !st.config.sidebar_open;
                    st.bump_revision();
                    st.config.sidebar_open
                };
                if opening {
                    self.pending_refresh = true;
                } else {
                    self.ui_state.search_focused = false;
                }
                vec![self.save_config_action(), HostAction::NotifyPluginUi]
            }
            ContainersUiMsg::RefreshNow => {
                self.pending_refresh = true;
                vec![HostAction::NotifyPluginUi]
            }
            ContainersUiMsg::SetRuntimeFilter(filter) => {
                self.ui_state.runtime_filter = filter;
                vec![HostAction::NotifyPluginUi]
            }
            ContainersUiMsg::FocusSearch(focused) => {
                self.ui_state.search_focused = focused;
                vec![HostAction::NotifyPluginUi]
            }
            ContainersUiMsg::SetSearchSelection { anchor, cursor } => {
                self.ui_state.search.set_selection(anchor, cursor);
                self.ui_state.search_focused = true;
                vec![HostAction::NotifyPluginUi]
            }
            ContainersUiMsg::ClearSearch => {
                self.ui_state.search.clear();
                vec![HostAction::NotifyPluginUi]
            }
            ContainersUiMsg::SelectKubeContext(ctx_name) => {
                {
                    let mut st = self.shared.write();
                    st.config.selected_kube_context = Some(ctx_name);
                    st.config.selected_kube_namespace = None;
                    st.bump_revision();
                }
                self.pending_refresh = true;
                vec![self.save_config_action(), HostAction::NotifyPluginUi]
            }
            ContainersUiMsg::SelectKubeNamespace(ns) => {
                {
                    let mut st = self.shared.write();
                    st.config.all_namespaces = false;
                    st.config.selected_kube_namespace = ns;
                    st.bump_revision();
                }
                self.pending_refresh = true;
                vec![self.save_config_action(), HostAction::NotifyPluginUi]
            }
            ContainersUiMsg::ToggleAllNamespaces => {
                {
                    let mut st = self.shared.write();
                    st.config.all_namespaces = !st.config.all_namespaces;
                    st.bump_revision();
                }
                self.pending_refresh = true;
                vec![self.save_config_action(), HostAction::NotifyPluginUi]
            }
            ContainersUiMsg::SetDefaultShell(shell) => {
                {
                    let mut st = self.shared.write();
                    st.config.default_shell = shell;
                    st.config.normalize();
                    st.bump_revision();
                }
                vec![self.save_config_action(), HostAction::NotifyPluginUi]
            }
            ContainersUiMsg::SetDefaultLogTail(lines) => {
                {
                    let mut st = self.shared.write();
                    st.config.default_log_tail = lines;
                    st.config.normalize();
                    st.bump_revision();
                }
                vec![self.save_config_action(), HostAction::NotifyPluginUi]
            }
            ContainersUiMsg::ToggleLogTimestamps => {
                {
                    let mut st = self.shared.write();
                    st.config.log_timestamps = !st.config.log_timestamps;
                    st.bump_revision();
                }
                vec![self.save_config_action(), HostAction::NotifyPluginUi]
            }
            ContainersUiMsg::SetAutoRefreshSecs(secs) => {
                {
                    let mut st = self.shared.write();
                    st.config.auto_refresh_secs = secs;
                    st.config.normalize();
                    st.bump_revision();
                }
                vec![self.save_config_action(), HostAction::NotifyPluginUi]
            }
            ContainersUiMsg::ToggleShowStopped => {
                {
                    let mut st = self.shared.write();
                    st.config.show_stopped_containers = !st.config.show_stopped_containers;
                    st.bump_revision();
                }
                vec![self.save_config_action(), HostAction::NotifyPluginUi]
            }
        }
    }

    fn flush_pending_refresh(&mut self, window: &Window, cx: &mut App) {
        if !self.pending_refresh {
            return;
        }
        self.pending_refresh = false;
        let window_handle = window.window_handle();
        let shared = Arc::clone(&self.shared);
        let (tx, rx) = tokio::sync::oneshot::channel::<()>();
        spawn_background_discovery(
            shared,
            Some(Box::new(move || {
                let _ = tx.send(());
            })),
        );
        cx.spawn(async move |cx| {
            let _ = cx.background_executor().spawn(rx).await;
            let _ = window_handle.update(cx, |_, window, _| {
                window.refresh();
            });
        })
        .detach();
    }

    fn ensure_poll_task(&mut self, window: &Window, cx: &mut App) {
        if self.poll_task.is_some() {
            return;
        }
        let shared = Arc::clone(&self.shared);
        let window_handle = window.window_handle();
        let bg = cx.background_executor().clone();
        self.poll_task = Some(cx.spawn(async move |cx| {
            loop {
                let interval = {
                    let st = shared.read();
                    if !st.active {
                        break;
                    }
                    st.config.auto_refresh_secs
                };
                let sleep_secs = if interval == 0 { 5 } else { interval.max(3) };
                bg.timer(Duration::from_secs(sleep_secs)).await;

                let should_poll = {
                    let st = shared.read();
                    st.active
                        && st.config.sidebar_open
                        && st.config.auto_refresh_secs > 0
                        && !st.snapshot.refreshing
                };
                if !should_poll {
                    continue;
                }

                let (tx, rx) = tokio::sync::oneshot::channel::<()>();
                spawn_background_discovery(
                    Arc::clone(&shared),
                    Some(Box::new(move || {
                        let _ = tx.send(());
                    })),
                );
                let _ = bg.spawn(rx).await;
                if window_handle
                    .update(cx, |_, window, _| {
                        window.refresh();
                    })
                    .is_err()
                {
                    break;
                }
            }
        }));
    }
}

impl UiPlugin for ContainersUiPlugin {
    fn id(&self) -> PluginId {
        PluginId::from(PLUGIN_ID)
    }

    fn capabilities(&self) -> PluginCapabilities {
        containers_capabilities()
    }

    fn priority(&self) -> i32 {
        120
    }

    fn on_activate(
        &mut self,
        _config: Option<&toml::Value>,
        _config_root: &Path,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        self.ensure_poll_task(window, cx);
        self.pending_refresh = true;
        self.flush_pending_refresh(window, cx);
        Vec::new()
    }

    fn on_deactivate(&mut self, _window: &mut Window, _cx: &mut App) -> Vec<HostAction> {
        self.poll_task = None;
        self.ui_state.search_focused = false;
        Vec::new()
    }

    fn handle_message(
        &mut self,
        msg: Box<dyn Any>,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        let Ok(msg) = msg.downcast::<ContainersUiMsg>() else {
            return Vec::new();
        };
        let actions = self.process_message(*msg);
        self.ensure_poll_task(window, cx);
        self.flush_pending_refresh(window, cx);
        actions
    }

    fn handle_command(
        &mut self,
        command_id: &CommandId,
        _view: &WorkspaceRenderView<'_>,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        let actions = match command_id.as_str() {
            CMD_TOGGLE_SIDEBAR => self.process_message(ContainersUiMsg::ToggleSidebar),
            CMD_REFRESH => self.process_message(ContainersUiMsg::RefreshNow),
            _ => Vec::new(),
        };
        self.ensure_poll_task(window, cx);
        self.flush_pending_refresh(window, cx);
        actions
    }

    fn handle_key_down(
        &mut self,
        keystroke: &Keystroke,
        view: &WorkspaceRenderView<'_>,
        _window: &mut Window,
        cx: &mut App,
    ) -> Option<Vec<HostAction>> {
        let sidebar_visible = self.sidebar_presence.is_visible()
            && !view.settings_open
            && view.active_overlay.is_none()
            && view.active_popover.is_none();
        if !sidebar_visible || !self.ui_state.search_focused {
            return None;
        }
        if keystroke.key == "escape" {
            if self.ui_state.search.text().is_empty() {
                self.ui_state.search_focused = false;
            } else {
                self.ui_state.search.clear();
            }
            return Some(vec![HostAction::NotifyPluginUi]);
        }
        match self.ui_state.search.handle_keystroke(keystroke, cx, false) {
            TextEditOutcome::Ignored => None,
            TextEditOutcome::SelectionChanged | TextEditOutcome::TextChanged => {
                Some(vec![HostAction::NotifyPluginUi])
            }
        }
    }

    fn handle_copy(&self, view: &WorkspaceRenderView<'_>) -> Option<String> {
        let sidebar_visible = self.sidebar_presence.is_visible()
            && !view.settings_open
            && view.active_overlay.is_none()
            && view.active_popover.is_none();
        if !sidebar_visible || !self.ui_state.search_focused {
            return None;
        }
        Some(
            self.ui_state
                .search
                .selected_text()
                .unwrap_or_default()
                .to_string(),
        )
    }

    fn handle_paste(
        &mut self,
        text: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Option<Vec<HostAction>> {
        let sidebar_visible = self.sidebar_presence.is_visible()
            && !view.settings_open
            && view.active_overlay.is_none()
            && view.active_popover.is_none();
        if !sidebar_visible || !self.ui_state.search_focused {
            return None;
        }
        self.ui_state.search.insert_single_line(text);
        Some(vec![HostAction::NotifyPluginUi])
    }

    fn render_titlebar_slot(
        &self,
        slot: TitlebarSlot,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Vec<AnyElement> {
        if slot != TitlebarSlot::Left {
            return Vec::new();
        }
        let ct = &view.theme.components;
        let motion = view.effective_motion();
        let open = self.shared.read().config.sidebar_open;
        let toggle_sink = Rc::clone(sink);

        let button = div()
            .flex_shrink_0()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                IconButton::new("containers-titlebar-toggle", IconName::Layers, ct)
                    .variant(ButtonVariant::Ghost)
                    .box_size(26.0)
                    .icon_size(ICON_TOOLBAR)
                    .active(open)
                    .tooltip_with_shortcut(
                        view.t("containers.tooltip.toggle_sidebar").into_owned(),
                        if cfg!(target_os = "macos") {
                            "⌘⌥D"
                        } else {
                            "Ctrl+Alt+D"
                        },
                    )
                    .motion(motion)
                    .on_click(move |window, cx| {
                        toggle_sink(
                            HostAction::plugin_message(PLUGIN_ID, ContainersUiMsg::ToggleSidebar),
                            window,
                            cx,
                        );
                    }),
            )
            .into_any_element();

        vec![button]
    }

    fn render_sidebar(
        &mut self,
        view: &WorkspaceRenderView<'_>,
        window: &Window,
        sink: &HostActionSink,
    ) -> Option<SidebarRenderOutput> {
        let target_open = self.shared.read().config.sidebar_open;
        self.sidebar_presence.sync_policy(view.motion);
        if self.sidebar_presence.target_open() != target_open {
            self.sidebar_presence.set_open(target_open);
        }

        let _ = self
            .sidebar_presence
            .tick(window, view.motion, view.reduce_motion);
        if !self.sidebar_presence.is_visible() {
            return None;
        }

        let (config, snapshot) = {
            let st = self.shared.read();
            (st.config.clone(), st.snapshot.clone())
        };
        let vw = f32::from(view.viewport_size.width);
        let max_w = if vw.is_finite() && vw > 0.0 {
            (vw * 0.42).clamp(220.0, 420.0)
        } else {
            420.0
        };
        let target_width = config.sidebar_width.clamp(220.0_f32.min(max_w), max_w);
        let panel = render_containers_sidebar(&config, &snapshot, &self.ui_state, view, sink);

        let is_animating = self.sidebar_presence.is_animating();
        let progress = self.sidebar_presence.clamped_value();
        let motion = view.effective_motion();
        let mut drawer_theme = view.theme.components;
        drawer_theme.surface = view.theme.sidebar_bg;
        let element = DrawerContainer::new(DrawerDock::Left, target_width, progress, &drawer_theme)
            .motion(motion)
            .child(panel)
            .into_any_element();

        Some(SidebarRenderOutput {
            element,
            is_animating,
        })
    }

    fn settings_tabs(&self) -> Vec<SettingsTabDescriptor> {
        let label = {
            let localized = pawsh_core::t("containers.settings.tab_label");
            if localized.as_ref() == "containers.settings.tab_label" {
                "Containers".to_string()
            } else {
                localized.into_owned()
            }
        };
        vec![SettingsTabDescriptor {
            id: TAB_CONTAINERS.to_string(),
            owner: PluginId::from(PLUGIN_ID),
            label,
            icon_path: Some(IconName::Layers.asset_path().to_string()),
            priority: 45,
        }]
    }

    fn render_settings_tab(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if tab_id != TAB_CONTAINERS {
            return None;
        }
        let (config, snapshot) = {
            let st = self.shared.read();
            (st.config.clone(), st.snapshot.clone())
        };
        Some(render_containers_settings_tab(
            &config, &snapshot, view, sink,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ui_plugin_processes_sidebar_filter_and_config_messages() {
        let shared = Arc::new(RwLock::new(ContainersSharedState::default()));
        let mut ui = ContainersUiPlugin::new(Arc::clone(&shared));

        assert!(!shared.read().config.sidebar_open);
        let actions = ui.process_message(ContainersUiMsg::ToggleSidebar);
        assert!(shared.read().config.sidebar_open);
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, HostAction::SavePluginConfig { .. }))
        );

        ui.process_message(ContainersUiMsg::SetRuntimeFilter(
            ContainersRuntimeFilter::Kubernetes,
        ));
        assert_eq!(
            ui.ui_state().runtime_filter,
            ContainersRuntimeFilter::Kubernetes
        );

        ui.process_message(ContainersUiMsg::SelectKubeContext("prod-eks".to_string()));
        assert_eq!(
            shared.read().config.selected_kube_context.as_deref(),
            Some("prod-eks")
        );

        ui.process_message(ContainersUiMsg::ToggleAllNamespaces);
        assert!(shared.read().config.all_namespaces);

        ui.process_message(ContainersUiMsg::SelectKubeNamespace(Some(
            "core".to_string(),
        )));
        assert!(!shared.read().config.all_namespaces);
        assert_eq!(
            shared.read().config.selected_kube_namespace.as_deref(),
            Some("core")
        );

        ui.process_message(ContainersUiMsg::SetAutoRefreshSecs(30));
        assert_eq!(shared.read().config.auto_refresh_secs, 30);

        let tabs = ui.settings_tabs();
        assert_eq!(tabs.len(), 1);
        assert_eq!(tabs[0].id, TAB_CONTAINERS);
    }
}
