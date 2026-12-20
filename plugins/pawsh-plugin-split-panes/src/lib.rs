//! Toggleable recursive binary split-pane layout, pane headers, zoom, and dividers plugin for Pawsh.
//!
//! When deactivated live at runtime, emits [`HostAction::PromoteSplitsToTabs`] so every secondary
//! split pane is promoted gracefully into its own top-level tab without killing any running shell.

pub mod i18n;
pub mod layout;

use gpui::{AnyElement, App, Window};
use pawsh_core::{LayoutNode, PaneId, PluginId, SessionId, SplitDirection, TabId};
use pawsh_plugin_api::{
    CommandId, CommandSpec, HostAction, KeybindingSpec, PawshPlugin, PluginActivateContext,
    PluginCapabilities, PluginCategory, PluginInitContext, PluginManifest, PluginResult,
    TitlebarSlot,
};
use pawsh_ui::{
    ActiveSessionSummary, HostActionSink, IconName, TabSummary, UiPlugin, WorkspaceRenderView,
};

pub const PLUGIN_ID: &str = "pawsh.split_panes";

pub const CMD_SPLIT_RIGHT: &str = "split.right";
pub const CMD_SPLIT_DOWN: &str = "split.down";
pub const CMD_TOGGLE_ZOOM: &str = "split.toggle_zoom";
pub const CMD_CLOSE_PANE: &str = "split.close_pane";
pub const CMD_FOCUS_NEXT: &str = "split.focus_next";
pub const CMD_FOCUS_PREV: &str = "split.focus_prev";

const CAPABILITIES: PluginCapabilities = PluginCapabilities::COMMANDS
    .union(PluginCapabilities::KEYBINDINGS)
    .union(PluginCapabilities::TITLEBAR_UI)
    .union(PluginCapabilities::WORKSPACE_LAYOUT);

/// Constructs the paired domain (`PawshPlugin`) and GPUI UI (`UiPlugin`) instances for
/// `pawsh.split_panes`.
pub fn create_plugin() -> (Box<dyn PawshPlugin>, Box<dyn UiPlugin>) {
    (
        Box::new(SplitPanesPlugin::new()),
        Box::new(SplitPanesUiPlugin::new()),
    )
}

/// Zero-UI lifecycle plugin registering split-pane commands and keybindings.
#[derive(Debug, Default)]
pub struct SplitPanesPlugin;

impl SplitPanesPlugin {
    pub fn new() -> Self {
        Self
    }
}

impl PawshPlugin for SplitPanesPlugin {
    fn manifest(&self) -> PluginManifest {
        PluginManifest {
            id: PluginId::from(PLUGIN_ID),
            name: "Split Panes",
            version: env!("CARGO_PKG_VERSION"),
            description: "Recursive split-pane layouts, drag-resizable dividers, pane headers, and pane zoom",
            author: "Pawsh",
            category: PluginCategory::Layout,
            capabilities: CAPABILITIES,
            optional_dependencies: &[],
            enabled_by_default: true,
        }
    }

    fn init(&mut self, ctx: &mut PluginInitContext<'_>) -> PluginResult<()> {
        ctx.register_translations(i18n::BUNDLES);
        Ok(())
    }

    fn activate(&mut self, ctx: &mut PluginActivateContext<'_>) -> PluginResult<()> {
        ctx.register_command(
            CommandSpec::new(CMD_SPLIT_RIGHT, PLUGIN_ID, "Split Right")
                .with_description("Split the focused pane side-by-side")
                .with_category("Layout")
                .with_icon(IconName::SplitHorizontal.asset_path())
                .with_keybinding(KeybindingSpec::new("cmd-d", "ctrl-shift-d"))
                .with_shortcut_hints("⌘D", "^⇧D"),
        )?;

        ctx.register_command(
            CommandSpec::new(CMD_SPLIT_DOWN, PLUGIN_ID, "Split Down")
                .with_description("Split the focused pane top-to-bottom")
                .with_category("Layout")
                .with_icon(IconName::SplitVertical.asset_path())
                .with_keybinding(KeybindingSpec::new("cmd-shift-d", "ctrl-shift-e"))
                .with_shortcut_hints("⌘⇧D", "^⇧E"),
        )?;

        ctx.register_command(
            CommandSpec::new(CMD_TOGGLE_ZOOM, PLUGIN_ID, "Toggle Pane Zoom")
                .with_description("Temporarily maximize or restore the focused pane")
                .with_category("Layout")
                .with_icon(IconName::Maximize.asset_path())
                .with_keybinding(KeybindingSpec::new("cmd-shift-enter", "ctrl-shift-enter"))
                .with_shortcut_hints("⌘⇧↵", "^⇧↵"),
        )?;

        ctx.register_command(
            CommandSpec::new(CMD_CLOSE_PANE, PLUGIN_ID, "Close Pane")
                .with_description("Close the focused split pane (or tab if single pane)")
                .with_category("Layout")
                .with_icon(IconName::Close.asset_path())
                .with_keybinding(KeybindingSpec::new("cmd-w", "ctrl-shift-w"))
                .with_shortcut_hints("⌘W", "^⇧W"),
        )?;

        ctx.register_command(
            CommandSpec::new(CMD_FOCUS_NEXT, PLUGIN_ID, "Focus Next Pane")
                .with_description("Move keyboard focus to the next split pane in the active tab")
                .with_category("Layout")
                .with_icon(IconName::ChevronRight.asset_path())
                .with_keybinding(KeybindingSpec::new("cmd-alt-right", "ctrl-alt-right"))
                .with_shortcut_hints("⌘⌥→", "^⌥→"),
        )?;

        ctx.register_command(
            CommandSpec::new(CMD_FOCUS_PREV, PLUGIN_ID, "Focus Previous Pane")
                .with_description(
                    "Move keyboard focus to the previous split pane in the active tab",
                )
                .with_category("Layout")
                .with_icon(IconName::ChevronRight.asset_path())
                .with_keybinding(KeybindingSpec::new("cmd-alt-left", "ctrl-alt-left"))
                .with_shortcut_hints("⌘⌥←", "^⌥←"),
        )?;

        Ok(())
    }
}

/// GPUI 0.3 UI plugin providing recursive split-pane layout rendering, titlebar controls,
/// tab split-count badges, and graceful deactivation promotion.
#[derive(Debug, Default)]
pub struct SplitPanesUiPlugin;

impl SplitPanesUiPlugin {
    pub fn new() -> Self {
        Self
    }

    /// Pure deactivation hook payload returned when `pawsh.split_panes` is toggled OFF.
    pub fn deactivate_actions() -> Vec<HostAction> {
        vec![HostAction::PromoteSplitsToTabs]
    }

    /// Pure command dispatcher converting split-pane [`CommandId`]s into [`HostAction`]s.
    pub fn dispatch_command(
        command_id: &CommandId,
        active_tab: TabId,
        active_pane: Option<PaneId>,
        all_sessions: &[ActiveSessionSummary],
    ) -> Vec<HostAction> {
        match command_id.as_str() {
            CMD_SPLIT_RIGHT => vec![HostAction::SplitActive {
                direction: SplitDirection::Horizontal,
                target: None,
            }],
            CMD_SPLIT_DOWN => vec![HostAction::SplitActive {
                direction: SplitDirection::Vertical,
                target: None,
            }],
            CMD_TOGGLE_ZOOM => {
                active_pane.map_or_default(|pane_id| vec![HostAction::TogglePaneZoom(pane_id)])
            }
            CMD_CLOSE_PANE => {
                active_pane.map_or_default(|pane_id| vec![HostAction::ClosePane(pane_id)])
            }
            CMD_FOCUS_NEXT => {
                layout::cycle_pane_in_tab(active_tab, active_pane, all_sessions, true)
                    .map_or_default(|pane_id| vec![HostAction::FocusPane(pane_id)])
            }
            CMD_FOCUS_PREV => {
                layout::cycle_pane_in_tab(active_tab, active_pane, all_sessions, false)
                    .map_or_default(|pane_id| vec![HostAction::FocusPane(pane_id)])
            }
            _ => Vec::new(),
        }
    }
}

impl UiPlugin for SplitPanesUiPlugin {
    fn id(&self) -> PluginId {
        PluginId::from(PLUGIN_ID)
    }

    fn capabilities(&self) -> PluginCapabilities {
        CAPABILITIES
    }

    fn priority(&self) -> i32 {
        20
    }

    fn on_deactivate(&mut self, _window: &mut Window, _cx: &mut App) -> Vec<HostAction> {
        SplitPanesUiPlugin::deactivate_actions()
    }

    fn handle_command(
        &mut self,
        command_id: &CommandId,
        view: &WorkspaceRenderView<'_>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        SplitPanesUiPlugin::dispatch_command(
            command_id,
            view.active_tab,
            view.active_pane,
            view.all_sessions,
        )
    }

    fn render_titlebar_slot(
        &self,
        slot: TitlebarSlot,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Vec<AnyElement> {
        match slot {
            TitlebarSlot::Right => layout::render_titlebar_split_buttons(view, sink),
            TitlebarSlot::Left => Vec::new(),
        }
    }

    fn render_tab_badge(
        &self,
        tab: &TabSummary,
        view: &WorkspaceRenderView<'_>,
    ) -> Option<AnyElement> {
        layout::render_tab_pane_badge(tab, view)
    }

    fn render_workspace_layout(
        &self,
        layout_tree: &LayoutNode,
        focused_pane: PaneId,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
        render_leaf: &mut dyn FnMut(PaneId, SessionId, bool) -> AnyElement,
    ) -> Option<AnyElement> {
        Some(layout::render_split_workspace_layout(
            layout_tree,
            focused_pane,
            view,
            sink,
            render_leaf,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Bounds, point, px, size};
    use pawsh_core::{ConnectionState, LOCAL_TRANSPORT_ID};
    use pawsh_plugin_api::PluginHost;
    use std::path::PathBuf;

    fn sample_session(tab_id: TabId, pane_id: PaneId, active: bool) -> ActiveSessionSummary {
        ActiveSessionSummary {
            tab_id,
            pane_id,
            session_id: SessionId::new(),
            transport_id: LOCAL_TRANSPORT_ID.to_string(),
            icon_path: Some("icons/terminal.svg".to_string()),
            title: "zsh".to_string(),
            subtitle: "Local Shell".to_string(),
            connection_state: ConnectionState::Connected,
            is_active: active,
        }
    }

    #[test]
    fn plugin_registers_and_purges_all_split_commands_and_keybindings() {
        let (domain, ui) = create_plugin();
        assert_eq!(ui.id(), PluginId::from(PLUGIN_ID));
        assert_eq!(ui.capabilities(), CAPABILITIES);

        let mut host = PluginHost::new();
        let id = host.register(domain).expect("register split panes");
        host.activate_configured(
            &pawsh_plugin_api::PluginsConfig::default(),
            &PathBuf::from("/tmp"),
        );
        assert!(host.is_active(&id));

        for cmd_id in [
            CMD_SPLIT_RIGHT,
            CMD_SPLIT_DOWN,
            CMD_TOGGLE_ZOOM,
            CMD_CLOSE_PANE,
            CMD_FOCUS_NEXT,
            CMD_FOCUS_PREV,
        ] {
            assert!(
                host.commands().get(&CommandId::from(cmd_id)).is_some(),
                "missing command {cmd_id}"
            );
        }
        assert_eq!(host.commands().active_keybindings().len(), 6);

        host.deactivate_plugin(&id).expect("deactivate split panes");
        assert!(!host.is_active(&id));
        assert_eq!(host.commands().all(), []);
        assert_eq!(
            host.commands().active_keybindings(),
            [] as [(&CommandId, &str, Option<&str>); 0]
        );
    }

    #[test]
    fn deactivate_promotes_splits_to_standalone_tabs() {
        let actions = SplitPanesUiPlugin::deactivate_actions();
        assert_eq!(actions.len(), 1);
        assert!(matches!(actions[0], HostAction::PromoteSplitsToTabs));
    }

    #[test]
    fn command_dispatch_handles_splits_zoom_close_and_focus_cycling() {
        let tab1 = TabId::new();
        let tab2 = TabId::new();
        let p1 = PaneId::new();
        let p2 = PaneId::new();
        let p3 = PaneId::new();
        let other_pane = PaneId::new();

        let sessions = vec![
            sample_session(tab1, p1, true),
            sample_session(tab1, p2, false),
            sample_session(tab1, p3, false),
            sample_session(tab2, other_pane, false),
        ];

        assert!(matches!(
            SplitPanesUiPlugin::dispatch_command(
                &CommandId::from(CMD_SPLIT_RIGHT),
                tab1,
                Some(p1),
                &sessions
            )[..],
            [HostAction::SplitActive {
                direction: SplitDirection::Horizontal,
                target: None,
            }]
        ));
        assert!(matches!(
            SplitPanesUiPlugin::dispatch_command(
                &CommandId::from(CMD_SPLIT_DOWN),
                tab1,
                Some(p1),
                &sessions
            )[..],
            [HostAction::SplitActive {
                direction: SplitDirection::Vertical,
                target: None,
            }]
        ));
        assert!(matches!(
            SplitPanesUiPlugin::dispatch_command(&CommandId::from(CMD_TOGGLE_ZOOM), tab1, Some(p2), &sessions)[..],
            [HostAction::TogglePaneZoom(id)] if id == p2
        ));
        assert!(matches!(
            SplitPanesUiPlugin::dispatch_command(&CommandId::from(CMD_CLOSE_PANE), tab1, Some(p2), &sessions)[..],
            [HostAction::ClosePane(id)] if id == p2
        ));

        // Forward focus wraps p3 -> p1 while ignoring tab2's pane
        assert!(matches!(
            SplitPanesUiPlugin::dispatch_command(&CommandId::from(CMD_FOCUS_NEXT), tab1, Some(p1), &sessions)[..],
            [HostAction::FocusPane(id)] if id == p2
        ));
        assert!(matches!(
            SplitPanesUiPlugin::dispatch_command(&CommandId::from(CMD_FOCUS_NEXT), tab1, Some(p3), &sessions)[..],
            [HostAction::FocusPane(id)] if id == p1
        ));
        // Backward focus wraps p1 -> p3
        assert!(matches!(
            SplitPanesUiPlugin::dispatch_command(&CommandId::from(CMD_FOCUS_PREV), tab1, Some(p1), &sessions)[..],
            [HostAction::FocusPane(id)] if id == p3
        ));
        // Single-pane tab emits nothing for focus cycling
        assert!(
            SplitPanesUiPlugin::dispatch_command(
                &CommandId::from(CMD_FOCUS_NEXT),
                tab2,
                Some(other_pane),
                &sessions
            )
            .is_empty()
        );
    }

    #[test]
    fn drag_ratio_and_tab_badge_helpers_behave_cleanly() {
        let bounds = Bounds {
            origin: point(px(100.0), px(50.0)),
            size: size(px(400.0), px(200.0)),
        };

        assert_eq!(
            layout::compute_drag_ratio(
                SplitDirection::Horizontal,
                point(px(300.0), px(100.0)),
                bounds
            ),
            Some(0.5)
        );
        // Clamped to MIN_RATIO / MAX_RATIO
        assert_eq!(
            layout::compute_drag_ratio(
                SplitDirection::Horizontal,
                point(px(102.0), px(100.0)),
                bounds
            ),
            Some(LayoutNode::MIN_RATIO)
        );
        assert_eq!(
            layout::compute_drag_ratio(
                SplitDirection::Vertical,
                point(px(200.0), px(290.0)),
                bounds
            ),
            Some(LayoutNode::MAX_RATIO)
        );
        // Degenerate zero-sized container returns None
        let zero = Bounds {
            origin: point(px(0.0), px(0.0)),
            size: size(px(0.0), px(0.0)),
        };
        assert_eq!(
            layout::compute_drag_ratio(SplitDirection::Horizontal, point(px(10.0), px(10.0)), zero),
            None
        );

        assert_eq!(layout::tab_pane_badge_text(0), None);
        assert_eq!(layout::tab_pane_badge_text(1), None);
        assert_eq!(layout::tab_pane_badge_text(2), Some("2".to_string()));
        assert_eq!(layout::tab_pane_badge_text(4), Some("4".to_string()));
    }

    #[test]
    fn i18n_bundles_register_and_have_en_zh_parity() {
        let en_keys: std::collections::BTreeSet<&str> =
            i18n::BUNDLE_EN.entries.iter().map(|(k, _)| *k).collect();
        let zh_keys: std::collections::BTreeSet<&str> =
            i18n::BUNDLE_ZH_CN.entries.iter().map(|(k, _)| *k).collect();
        assert_eq!(en_keys, zh_keys);

        let cmd_en: std::collections::BTreeSet<&str> = i18n::CMD_BUNDLE_EN
            .entries
            .iter()
            .map(|(k, _)| *k)
            .collect();
        let cmd_zh: std::collections::BTreeSet<&str> = i18n::CMD_BUNDLE_ZH_CN
            .entries
            .iter()
            .map(|(k, _)| *k)
            .collect();
        assert_eq!(cmd_en, cmd_zh);

        let (domain, _) = create_plugin();
        let mut host = PluginHost::new();
        host.register(domain).unwrap();
        assert_eq!(host.i18n().t("split_panes.zoomed"), "Zoomed");
        host.i18n().set_locale(pawsh_core::Locale::ZhCn);
        assert_eq!(host.i18n().t("split_panes.zoomed"), "已放大");
    }
}
