//! Toggleable recursive binary split-pane layout, pane headers, zoom, and dividers plugin for Pawsh.
//!
//! When deactivated live at runtime, emits [`HostAction::PromoteSplitsToTabs`] so every secondary
//! split pane is promoted gracefully into its own top-level tab without killing any running shell.

pub mod i18n;
pub mod layout;

pub use layout::{
    DEFAULT_RESIZE_STEP, SplitLayoutOutcome, SplitRatioUpdate, apply_layout_command,
    break_pane_to_tab, equalize_panes, focus_pane_in_direction, resize_pane_along_axis,
    resize_pane_in_direction, rotate_panes_clockwise, rotate_panes_counter_clockwise,
    swap_pane_in_direction, swap_pane_next,
};

use gpui_kit::{AnyElement, App, Window};
use pawsh_core::{LayoutNode, PaneId, PluginId, SessionId, SplitDirection, TabId};
use pawsh_plugin_api::{
    CommandId, CommandSpec, HookFlags, HostAction, KeybindingSpec, PawshPlugin,
    PluginActivateContext, PluginCapabilities, PluginCategory, PluginInitContext, PluginManifest,
    PluginResult, TitlebarButtonDescriptor, TitlebarSlot,
};
use pawsh_ui::{
    ActiveSessionSummary, HostActionSink, IconName, TabSummary, UiPlugin, WorkspaceRenderView,
};
use std::cell::RefCell;

pub const PLUGIN_ID: &str = "pawsh.split_panes";
pub const TITLEBAR_BTN_SPLIT_RIGHT: &str = "pawsh.split_panes.split_right";
pub const TITLEBAR_BTN_SPLIT_DOWN: &str = "pawsh.split_panes.split_down";

pub const CMD_SPLIT_RIGHT: &str = "split.right";
pub const CMD_SPLIT_DOWN: &str = "split.down";
pub const CMD_TOGGLE_ZOOM: &str = "split.toggle_zoom";
pub const CMD_CLOSE_PANE: &str = "split.close_pane";
pub const CMD_FOCUS_NEXT: &str = "split.focus_next";
pub const CMD_FOCUS_PREV: &str = "split.focus_prev";

pub const CMD_FOCUS_UP: &str = "pawsh.split_panes.focus_up";
pub const CMD_FOCUS_DOWN: &str = "pawsh.split_panes.focus_down";
pub const CMD_FOCUS_LEFT: &str = "pawsh.split_panes.focus_left";
pub const CMD_FOCUS_RIGHT: &str = "pawsh.split_panes.focus_right";

pub const CMD_RESIZE_UP: &str = "pawsh.split_panes.resize_up";
pub const CMD_RESIZE_DOWN: &str = "pawsh.split_panes.resize_down";
pub const CMD_RESIZE_LEFT: &str = "pawsh.split_panes.resize_left";
pub const CMD_RESIZE_RIGHT: &str = "pawsh.split_panes.resize_right";

pub const CMD_EQUALIZE: &str = "pawsh.split_panes.equalize";

pub const CMD_SWAP_NEXT: &str = "pawsh.split_panes.swap_next";
pub const CMD_SWAP_UP: &str = "pawsh.split_panes.swap_up";
pub const CMD_SWAP_DOWN: &str = "pawsh.split_panes.swap_down";
pub const CMD_SWAP_LEFT: &str = "pawsh.split_panes.swap_left";
pub const CMD_SWAP_RIGHT: &str = "pawsh.split_panes.swap_right";

pub const CMD_BREAK_TO_TAB: &str = "pawsh.split_panes.break_to_tab";
pub const CMD_ROTATE_CW: &str = "pawsh.split_panes.rotate_clockwise";
pub const CMD_ROTATE_CCW: &str = "pawsh.split_panes.rotate_counter_clockwise";

/// Complete ordered list of all command IDs registered by `pawsh.split_panes`.
pub const ALL_COMMAND_IDS: [&str; 23] = [
    CMD_SPLIT_RIGHT,
    CMD_SPLIT_DOWN,
    CMD_TOGGLE_ZOOM,
    CMD_CLOSE_PANE,
    CMD_FOCUS_NEXT,
    CMD_FOCUS_PREV,
    CMD_FOCUS_UP,
    CMD_FOCUS_DOWN,
    CMD_FOCUS_LEFT,
    CMD_FOCUS_RIGHT,
    CMD_RESIZE_UP,
    CMD_RESIZE_DOWN,
    CMD_RESIZE_LEFT,
    CMD_RESIZE_RIGHT,
    CMD_EQUALIZE,
    CMD_SWAP_NEXT,
    CMD_SWAP_UP,
    CMD_SWAP_DOWN,
    CMD_SWAP_LEFT,
    CMD_SWAP_RIGHT,
    CMD_BREAK_TO_TAB,
    CMD_ROTATE_CW,
    CMD_ROTATE_CCW,
];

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
            description: "Split-pane layouts, resize, swap, break-to-tab, and zoom",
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
                .with_description("Close the focused pane")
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
                .with_icon(IconName::ChevronLeft.asset_path())
                .with_keybinding(KeybindingSpec::new("cmd-alt-left", "ctrl-alt-left"))
                .with_shortcut_hints("⌘⌥←", "^⌥←"),
        )?;

        // --- Spatial Directional Pane Focus ---
        ctx.register_command(
            CommandSpec::new(CMD_FOCUS_UP, PLUGIN_ID, "Focus Pane Up")
                .with_description("Move keyboard focus to the adjacent split pane above")
                .with_category("Layout")
                .with_icon(IconName::ChevronUp.asset_path())
                .with_keybinding(KeybindingSpec::new("ctrl-shift-up", "ctrl-shift-up"))
                .with_shortcut_hints("^⇧↑", "Ctrl+Shift+↑"),
        )?;

        ctx.register_command(
            CommandSpec::new(CMD_FOCUS_DOWN, PLUGIN_ID, "Focus Pane Down")
                .with_description("Move keyboard focus to the adjacent split pane below")
                .with_category("Layout")
                .with_icon(IconName::ChevronDown.asset_path())
                .with_keybinding(KeybindingSpec::new("ctrl-shift-down", "ctrl-shift-down"))
                .with_shortcut_hints("^⇧↓", "Ctrl+Shift+↓"),
        )?;

        ctx.register_command(
            CommandSpec::new(CMD_FOCUS_LEFT, PLUGIN_ID, "Focus Pane Left")
                .with_description("Move keyboard focus to the adjacent split pane to the left")
                .with_category("Layout")
                .with_icon(IconName::ChevronLeft.asset_path())
                .with_keybinding(KeybindingSpec::new("ctrl-shift-left", "ctrl-shift-left"))
                .with_shortcut_hints("^⇧←", "Ctrl+Shift+←"),
        )?;

        ctx.register_command(
            CommandSpec::new(CMD_FOCUS_RIGHT, PLUGIN_ID, "Focus Pane Right")
                .with_description("Move keyboard focus to the adjacent split pane to the right")
                .with_category("Layout")
                .with_icon(IconName::ChevronRight.asset_path())
                .with_keybinding(KeybindingSpec::new("ctrl-shift-right", "ctrl-shift-right"))
                .with_shortcut_hints("^⇧→", "Ctrl+Shift+→"),
        )?;

        // --- Keyboard Pane Resizing ---
        ctx.register_command(
            CommandSpec::new(CMD_RESIZE_UP, PLUGIN_ID, "Resize Pane Up")
                .with_description("Shift the focused pane's horizontal divider upward")
                .with_category("Layout")
                .with_icon(IconName::ArrowUp.asset_path())
                .with_keybinding(KeybindingSpec::new("alt-shift-up", "alt-shift-up"))
                .with_shortcut_hints("⌥⇧↑", "Alt+Shift+↑"),
        )?;

        ctx.register_command(
            CommandSpec::new(CMD_RESIZE_DOWN, PLUGIN_ID, "Resize Pane Down")
                .with_description("Shift the focused pane's horizontal divider downward")
                .with_category("Layout")
                .with_icon(IconName::ArrowDown.asset_path())
                .with_keybinding(KeybindingSpec::new("alt-shift-down", "alt-shift-down"))
                .with_shortcut_hints("⌥⇧↓", "Alt+Shift+↓"),
        )?;

        ctx.register_command(
            CommandSpec::new(CMD_RESIZE_LEFT, PLUGIN_ID, "Resize Pane Left")
                .with_description("Shift the focused pane's vertical divider to the left")
                .with_category("Layout")
                .with_icon(IconName::ArrowLeft.asset_path())
                .with_keybinding(KeybindingSpec::new("alt-shift-left", "alt-shift-left"))
                .with_shortcut_hints("⌥⇧←", "Alt+Shift+←"),
        )?;

        ctx.register_command(
            CommandSpec::new(CMD_RESIZE_RIGHT, PLUGIN_ID, "Resize Pane Right")
                .with_description("Shift the focused pane's vertical divider to the right")
                .with_category("Layout")
                .with_icon(IconName::ArrowRight.asset_path())
                .with_keybinding(KeybindingSpec::new("alt-shift-right", "alt-shift-right"))
                .with_shortcut_hints("⌥⇧→", "Alt+Shift+→"),
        )?;

        // --- Equalize, Swap & Break-to-Tab ---
        ctx.register_command(
            CommandSpec::new(CMD_EQUALIZE, PLUGIN_ID, "Equalize Panes")
                .with_description(
                    "Distribute space evenly across all split panes in the active tab",
                )
                .with_category("Layout")
                .with_icon(IconName::LayoutGrid.asset_path())
                .with_keybinding(KeybindingSpec::new("cmd-alt-=", "ctrl-alt-="))
                .with_shortcut_hints("⌘⌥=", "Ctrl+Alt+="),
        )?;

        ctx.register_command(
            CommandSpec::new(CMD_SWAP_NEXT, PLUGIN_ID, "Swap with Next Pane")
                .with_description(
                    "Swap the focused pane's position with the next pane in the active tab",
                )
                .with_category("Layout")
                .with_icon(IconName::ArrowLeftRight.asset_path())
                .with_keybinding(KeybindingSpec::new("cmd-alt-s", "ctrl-alt-s"))
                .with_shortcut_hints("⌘⌥S", "Ctrl+Alt+S"),
        )?;

        ctx.register_command(
            CommandSpec::new(CMD_SWAP_UP, PLUGIN_ID, "Swap Pane Up")
                .with_description("Swap the focused pane with the adjacent pane above")
                .with_category("Layout")
                .with_icon(IconName::ArrowUp.asset_path())
                .with_keybinding(KeybindingSpec::new("cmd-alt-shift-up", "ctrl-alt-shift-up"))
                .with_shortcut_hints("⌘⌥⇧↑", "Ctrl+Alt+Shift+↑"),
        )?;

        ctx.register_command(
            CommandSpec::new(CMD_SWAP_DOWN, PLUGIN_ID, "Swap Pane Down")
                .with_description("Swap the focused pane with the adjacent pane below")
                .with_category("Layout")
                .with_icon(IconName::ArrowDown.asset_path())
                .with_keybinding(KeybindingSpec::new(
                    "cmd-alt-shift-down",
                    "ctrl-alt-shift-down",
                ))
                .with_shortcut_hints("⌘⌥⇧↓", "Ctrl+Alt+Shift+↓"),
        )?;

        ctx.register_command(
            CommandSpec::new(CMD_SWAP_LEFT, PLUGIN_ID, "Swap Pane Left")
                .with_description("Swap the focused pane with the adjacent pane to the left")
                .with_category("Layout")
                .with_icon(IconName::ArrowLeft.asset_path())
                .with_keybinding(KeybindingSpec::new(
                    "cmd-alt-shift-left",
                    "ctrl-alt-shift-left",
                ))
                .with_shortcut_hints("⌘⌥⇧←", "Ctrl+Alt+Shift+←"),
        )?;

        ctx.register_command(
            CommandSpec::new(CMD_SWAP_RIGHT, PLUGIN_ID, "Swap Pane Right")
                .with_description("Swap the focused pane with the adjacent pane to the right")
                .with_category("Layout")
                .with_icon(IconName::ArrowRight.asset_path())
                .with_keybinding(KeybindingSpec::new(
                    "cmd-alt-shift-right",
                    "ctrl-alt-shift-right",
                ))
                .with_shortcut_hints("⌘⌥⇧→", "Ctrl+Alt+Shift+→"),
        )?;

        ctx.register_command(
            CommandSpec::new(CMD_BREAK_TO_TAB, PLUGIN_ID, "Break Pane to Tab")
                .with_description("Move the focused pane to a new tab")
                .with_category("Layout")
                .with_icon(IconName::ExternalLink.asset_path())
                .with_keybinding(KeybindingSpec::new("cmd-alt-shift-t", "ctrl-alt-shift-t"))
                .with_shortcut_hints("⌘⌥⇧T", "Ctrl+Alt+Shift+T"),
        )?;

        ctx.register_command(
            CommandSpec::new(CMD_ROTATE_CW, PLUGIN_ID, "Rotate Panes Clockwise")
                .with_description("Rotate all split panes in the active tab clockwise")
                .with_category("Layout")
                .with_icon(IconName::RefreshCw.asset_path())
                .with_keybinding(KeybindingSpec::new("cmd-alt-shift-]", "ctrl-alt-shift-]"))
                .with_shortcut_hints("⌘⌥⇧]", "Ctrl+Alt+Shift+]"),
        )?;

        ctx.register_command(
            CommandSpec::new(CMD_ROTATE_CCW, PLUGIN_ID, "Rotate Panes Counter-Clockwise")
                .with_description("Rotate all split panes in the active tab counter-clockwise")
                .with_category("Layout")
                .with_icon(IconName::RotateCcw.asset_path())
                .with_keybinding(KeybindingSpec::new("cmd-alt-shift-[", "ctrl-alt-shift-["))
                .with_shortcut_hints("⌘⌥⇧[", "Ctrl+Alt+Shift+["),
        )?;

        Ok(())
    }
}

/// GPUI 0.3 UI plugin providing recursive split-pane layout rendering, titlebar controls,
/// tab split-count badges, spatial layout helpers, and graceful deactivation promotion.
#[derive(Debug, Default)]
pub struct SplitPanesUiPlugin {
    last_layout: RefCell<Option<(TabId, LayoutNode)>>,
}

impl SplitPanesUiPlugin {
    pub fn new() -> Self {
        Self::default()
    }

    /// Pure deactivation hook payload returned when `pawsh.split_panes` is toggled OFF.
    pub fn deactivate_actions() -> Vec<HostAction> {
        vec![HostAction::PromoteSplitsToTabs]
    }

    /// Pure command dispatcher converting split-pane [`CommandId`]s into [`HostAction`]s
    /// without requiring access to the active [`LayoutNode`].
    pub fn dispatch_command(
        command_id: &CommandId,
        active_tab: TabId,
        active_pane: Option<PaneId>,
        all_sessions: &[ActiveSessionSummary],
    ) -> Vec<HostAction> {
        Self::dispatch_command_with_layout(command_id, active_tab, active_pane, all_sessions, None)
    }

    /// Pure command dispatcher converting split-pane [`CommandId`]s into [`HostAction`]s
    /// using the active tab's [`LayoutNode`] for spatial focus, keyboard resize, and equalize.
    pub fn dispatch_command_with_layout(
        command_id: &CommandId,
        active_tab: TabId,
        active_pane: Option<PaneId>,
        all_sessions: &[ActiveSessionSummary],
        layout_tree: Option<&LayoutNode>,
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
            CMD_FOCUS_UP | CMD_FOCUS_DOWN | CMD_FOCUS_LEFT | CMD_FOCUS_RIGHT | CMD_RESIZE_UP
            | CMD_RESIZE_DOWN | CMD_RESIZE_LEFT | CMD_RESIZE_RIGHT | CMD_EQUALIZE => {
                let (Some(tree), Some(pane_id)) = (layout_tree, active_pane) else {
                    return Vec::new();
                };
                let mut cloned = tree.clone();
                match apply_layout_command(&mut cloned, pane_id, command_id) {
                    Some(SplitLayoutOutcome::Focused(target)) => {
                        vec![HostAction::FocusPane(target)]
                    }
                    Some(SplitLayoutOutcome::RatiosUpdated(updates)) => updates
                        .into_iter()
                        .map(|u| HostAction::SetSplitRatio {
                            tab_id: active_tab,
                            path: u.path,
                            ratio: u.ratio,
                        })
                        .collect(),
                    _ => Vec::new(),
                }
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

    fn subscribed_events(&self) -> HookFlags {
        HookFlags::empty()
    }

    fn wants_input(&self, _view: &WorkspaceRenderView<'_>) -> bool {
        false
    }

    fn on_deactivate(&mut self, _window: &mut Window, _cx: &mut App) -> Vec<HostAction> {
        *self.last_layout.borrow_mut() = None;
        SplitPanesUiPlugin::deactivate_actions()
    }

    fn handle_command(
        &mut self,
        command_id: &CommandId,
        view: &WorkspaceRenderView<'_>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        let cached = self.last_layout.borrow();
        let layout_tree = cached
            .as_ref()
            .filter(|(tab_id, _)| *tab_id == view.active_tab)
            .map(|(_, tree)| tree);
        SplitPanesUiPlugin::dispatch_command_with_layout(
            command_id,
            view.active_tab,
            view.active_pane,
            view.all_sessions,
            layout_tree,
        )
    }

    fn titlebar_buttons(&self) -> Vec<TitlebarButtonDescriptor> {
        vec![
            TitlebarButtonDescriptor {
                id: TITLEBAR_BTN_SPLIT_RIGHT.to_string(),
                owner: self.id(),
                slot: TitlebarSlot::Right,
                label: i18n::SplitPanesCmdKey::SplitRightTitle.key().to_string(),
                icon_path: Some(IconName::SplitHorizontal.asset_path().to_string()),
            },
            TitlebarButtonDescriptor {
                id: TITLEBAR_BTN_SPLIT_DOWN.to_string(),
                owner: self.id(),
                slot: TitlebarSlot::Right,
                label: i18n::SplitPanesCmdKey::SplitDownTitle.key().to_string(),
                icon_path: Some(IconName::SplitVertical.asset_path().to_string()),
            },
        ]
    }

    fn render_titlebar_slot(
        &self,
        slot: TitlebarSlot,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Vec<AnyElement> {
        self.render_titlebar_slot_filtered(slot, view, &[], sink)
    }

    fn render_titlebar_slot_filtered(
        &self,
        slot: TitlebarSlot,
        view: &WorkspaceRenderView<'_>,
        hidden_buttons: &[String],
        sink: &HostActionSink,
    ) -> Vec<AnyElement> {
        match slot {
            TitlebarSlot::Right => {
                let show_right = !hidden_buttons.iter().any(|h| h == TITLEBAR_BTN_SPLIT_RIGHT);
                let show_down = !hidden_buttons.iter().any(|h| h == TITLEBAR_BTN_SPLIT_DOWN);
                layout::render_titlebar_split_buttons_filtered(view, show_right, show_down, sink)
            }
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
        *self.last_layout.borrow_mut() = Some((view.active_tab, layout_tree.clone()));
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
    use gpui_kit::{Bounds, point, px, size};
    use pawsh_core::{ConnectionState, LOCAL_TRANSPORT_ID, SpatialDirection};
    use pawsh_plugin_api::{KeybindingPlatform, KeybindingsConfig, PluginHost};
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
    fn plugin_registers_and_purges_all_split_commands_and_keybindings_without_conflicts() {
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

        for cmd_id in ALL_COMMAND_IDS {
            assert!(
                host.commands().get(&CommandId::from(cmd_id)).is_some(),
                "missing command {cmd_id}"
            );
        }
        assert_eq!(
            host.commands().active_keybindings().len(),
            ALL_COMMAND_IDS.len()
        );

        // Verify `split.down` retains Windows/Linux `ctrl-shift-e` default.
        let split_down = host
            .commands()
            .get(&CommandId::from(CMD_SPLIT_DOWN))
            .unwrap();
        assert_eq!(
            split_down.default_chords_for_platform(KeybindingPlatform::Other),
            vec!["ctrl-shift-e"]
        );

        // Verify ZERO shortcut conflicts within the plugin on both macOS and Windows/Linux.
        let empty_overrides = KeybindingsConfig::new();
        for platform in [KeybindingPlatform::MacOs, KeybindingPlatform::Other] {
            let conflicts =
                host.commands()
                    .detect_keybinding_conflicts(&empty_overrides, &[], platform);
            assert!(
                conflicts.is_empty(),
                "unexpected internal keybinding conflicts on {platform:?}: {conflicts:?}"
            );
        }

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
    fn spatial_focus_resize_equalize_swap_and_break_to_tab_layout_transitions() {
        // Build a 2x2 grid:
        // +----+----+
        // | p1 | p2 |
        // +----+----+
        // | p3 | p4 |
        // +----+----+
        let tab = TabId::new();
        let p1 = PaneId::new();
        let s1 = SessionId::new();
        let p2 = PaneId::new();
        let s2 = SessionId::new();
        let p3 = PaneId::new();
        let s3 = SessionId::new();
        let p4 = PaneId::new();
        let s4 = SessionId::new();

        let mut tree = LayoutNode::leaf(p1, s1);
        assert!(tree.split_pane(p1, SplitDirection::Horizontal, p2, s2));
        assert!(tree.split_pane(p1, SplitDirection::Vertical, p3, s3));
        assert!(tree.split_pane(p2, SplitDirection::Vertical, p4, s4));

        // Spatial directional focus via helpers and HostAction dispatch
        assert_eq!(
            focus_pane_in_direction(&tree, p1, SpatialDirection::Right),
            Some(p2)
        );
        assert_eq!(
            focus_pane_in_direction(&tree, p1, SpatialDirection::Down),
            Some(p3)
        );
        assert_eq!(
            focus_pane_in_direction(&tree, p4, SpatialDirection::Up),
            Some(p2)
        );
        assert_eq!(
            focus_pane_in_direction(&tree, p4, SpatialDirection::Left),
            Some(p3)
        );
        assert_eq!(
            focus_pane_in_direction(&tree, p1, SpatialDirection::Up),
            None
        );

        let focus_actions = SplitPanesUiPlugin::dispatch_command_with_layout(
            &CommandId::from(CMD_FOCUS_RIGHT),
            tab,
            Some(p1),
            &[],
            Some(&tree),
        );
        assert!(matches!(focus_actions[..], [HostAction::FocusPane(id)] if id == p2));

        // Keyboard resize right increases root horizontal ratio by DEFAULT_RESIZE_STEP
        let resize_actions = SplitPanesUiPlugin::dispatch_command_with_layout(
            &CommandId::from(CMD_RESIZE_RIGHT),
            tab,
            Some(p1),
            &[],
            Some(&tree),
        );
        assert_eq!(resize_actions.len(), 1);
        match &resize_actions[0] {
            HostAction::SetSplitRatio {
                tab_id,
                path,
                ratio,
            } => {
                assert_eq!(*tab_id, tab);
                assert_eq!(path.as_slice(), [] as [bool; 0]);
                assert!((*ratio - (0.5 + DEFAULT_RESIZE_STEP)).abs() < 1e-5);
            }
            other => panic!("expected SetSplitRatio, got {other:?}"),
        }

        // Apply resize directly via apply_layout_command & axis helper
        assert!(matches!(
            apply_layout_command(&mut tree, p1, &CommandId::from(CMD_RESIZE_RIGHT)),
            Some(SplitLayoutOutcome::RatiosUpdated(ref u)) if u.len() == 1
        ));
        assert!(matches!(
            apply_layout_command(&mut tree, p1, &CommandId::from(CMD_RESIZE_DOWN)),
            Some(SplitLayoutOutcome::RatiosUpdated(ref u)) if u.len() == 1
        ));
        let axis_updates = resize_pane_along_axis(&mut tree, p2, SplitDirection::Vertical, 0.1);
        assert_eq!(axis_updates.len(), 1);

        // Equalize restores all split ratios cleanly back to 0.5
        let eq_updates = equalize_panes(&mut tree);
        assert_eq!(eq_updates.len(), 3);
        for update in &eq_updates {
            assert!((update.ratio - 0.5).abs() < 1e-5);
        }

        // Directional swap: swap p1 right -> exchanges with p2
        assert_eq!(
            apply_layout_command(&mut tree, p1, &CommandId::from(CMD_SWAP_RIGHT)),
            Some(SplitLayoutOutcome::Swapped {
                active: p1,
                partner: p2,
            })
        );
        // After swapping p1 <-> p2, p2 is now on top-left and p1 is top-right
        assert_eq!(
            focus_pane_in_direction(&tree, p2, SpatialDirection::Right),
            Some(p1)
        );
        // Swap next cycles p2 with next leaf in DFS order
        assert!(matches!(
            apply_layout_command(&mut tree, p2, &CommandId::from(CMD_SWAP_NEXT)),
            Some(SplitLayoutOutcome::Swapped { active, .. }) if active == p2
        ));

        // Break pane to tab extracts p4 and preserves remaining 3 panes
        let outcome = apply_layout_command(&mut tree, p4, &CommandId::from(CMD_BREAK_TO_TAB));
        match outcome {
            Some(SplitLayoutOutcome::BrokenToTab {
                extracted,
                remaining,
            }) => {
                assert_eq!(extracted.pane_id, p4);
                assert_eq!(extracted.session_id, s4);
                assert_eq!(remaining.pane_count(), 3);
                assert!(!remaining.contains_pane(p4));
            }
            other => panic!("expected BrokenToTab, got {other:?}"),
        }

        // Single-pane layout refuses break_pane_to_tab without losing the pane
        let solo = LayoutNode::leaf(p1, s1);
        break_pane_to_tab(solo, p1).unwrap_err();
    }

    #[test]
    fn rotate_panes_commands_handle_2_3_and_nested_trees_with_cycle_identity() {
        let (p1, s1) = (PaneId::new(), SessionId::new());
        let (p2, s2) = (PaneId::new(), SessionId::new());
        let (p3, s3) = (PaneId::new(), SessionId::new());
        let (p4, s4) = (PaneId::new(), SessionId::new());

        // 2-pane cycle (2 CW rotations == identity)
        let mut two = LayoutNode::leaf(p1, s1);
        assert!(two.split_pane(p1, SplitDirection::Horizontal, p2, s2));
        let orig_two = two.clone();
        assert_eq!(
            apply_layout_command(&mut two, p1, &CommandId::from(CMD_ROTATE_CW)),
            Some(SplitLayoutOutcome::Rotated { clockwise: true })
        );
        assert_eq!(two.pane_ids(), vec![p2, p1]);
        assert_eq!(
            apply_layout_command(&mut two, p1, &CommandId::from(CMD_ROTATE_CW)),
            Some(SplitLayoutOutcome::Rotated { clockwise: true })
        );
        assert_eq!(two, orig_two);

        // 3-pane cycle (3 CW rotations == identity; CCW is exact inverse)
        let mut three = LayoutNode::leaf(p1, s1);
        assert!(three.split_pane(p1, SplitDirection::Horizontal, p2, s2));
        assert!(three.split_pane(p2, SplitDirection::Vertical, p3, s3));
        let orig_three = three.clone();
        assert!(rotate_panes_clockwise(&mut three));
        assert_eq!(three.pane_ids(), vec![p3, p1, p2]);
        assert!(rotate_panes_counter_clockwise(&mut three));
        assert_eq!(three, orig_three);

        // Nested 4-pane tree preserves structure & returns to identity after 4 rotations
        let mut nested = LayoutNode::leaf(p1, s1);
        assert!(nested.split_pane(p1, SplitDirection::Horizontal, p2, s2));
        assert!(nested.split_pane(p1, SplitDirection::Vertical, p3, s3));
        assert!(nested.split_pane(p2, SplitDirection::Vertical, p4, s4));
        let orig_nested = nested.clone();
        for _ in 0..4 {
            assert_eq!(
                apply_layout_command(&mut nested, p1, &CommandId::from(CMD_ROTATE_CCW)),
                Some(SplitLayoutOutcome::Rotated { clockwise: false })
            );
        }
        assert_eq!(nested, orig_nested);

        // Single-pane layout is a no-op
        let mut solo = LayoutNode::leaf(p1, s1);
        assert_eq!(
            apply_layout_command(&mut solo, p1, &CommandId::from(CMD_ROTATE_CW)),
            None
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
        let en_keys: std::collections::BTreeSet<String> = i18n::BUNDLE_EN
            .collect_entries()
            .into_iter()
            .map(|(k, _)| k)
            .collect();
        let zh_keys: std::collections::BTreeSet<String> = i18n::BUNDLE_ZH_CN
            .collect_entries()
            .into_iter()
            .map(|(k, _)| k)
            .collect();
        assert_eq!(en_keys, zh_keys);

        let cmd_en: std::collections::BTreeSet<String> = i18n::CMD_BUNDLE_EN
            .collect_entries()
            .into_iter()
            .map(|(k, _)| k)
            .collect();
        let cmd_zh: std::collections::BTreeSet<String> = i18n::CMD_BUNDLE_ZH_CN
            .collect_entries()
            .into_iter()
            .map(|(k, _)| k)
            .collect();
        assert_eq!(cmd_en, cmd_zh);

        // Every registered command ID must have both `.title` and `.desc` i18n keys.
        for cmd_id in ALL_COMMAND_IDS {
            assert!(
                cmd_en.contains(format!("cmd.{cmd_id}.title").as_str()),
                "missing EN title for {cmd_id}"
            );
            assert!(
                cmd_en.contains(format!("cmd.{cmd_id}.desc").as_str()),
                "missing EN desc for {cmd_id}"
            );
        }

        let (domain, _) = create_plugin();
        let mut host = PluginHost::new();
        host.register(domain).unwrap();
        assert_eq!(host.i18n().t("split_panes.zoomed"), "Zoomed");
        assert_eq!(
            host.i18n().t("cmd.pawsh.split_panes.equalize.title"),
            "Equalize Panes"
        );
        host.i18n().set_locale(pawsh_core::Locale::ZhCn);
        assert_eq!(host.i18n().t("split_panes.zoomed"), "已放大");
        assert_eq!(
            host.i18n().t("cmd.pawsh.split_panes.equalize.title"),
            "均分所有窗格"
        );
    }

    #[test]
    fn titlebar_split_buttons_filter_independently() {
        let (_, ui) = create_plugin();
        let ids: Vec<String> = ui.titlebar_buttons().into_iter().map(|b| b.id).collect();
        assert_eq!(
            ids,
            vec![
                TITLEBAR_BTN_SPLIT_RIGHT.to_string(),
                TITLEBAR_BTN_SPLIT_DOWN.to_string(),
            ]
        );

        let theme = pawsh_ui::ResolvedTheme::core_default();
        let motion = pawsh_ui::MotionPolicy::instant();
        let i18n = pawsh_core::I18nRegistry::new().snapshot();
        let cmds = pawsh_plugin_api::CommandRegistry::new();
        let services = pawsh_plugin_api::ServiceRegistry::new();
        let sink: HostActionSink = std::rc::Rc::new(|_, _, _| {});
        let view = WorkspaceRenderView {
            window_id: pawsh_core::WindowId::new(),
            theme: &theme,
            motion: &motion,
            i18n: &i18n,
            system_tone: pawsh_core::ThemeTone::Dark,
            system_accent: None,
            terminal_settings: &pawsh_ui::TerminalSettings::default(),
            active_sessions_display: pawsh_ui::ActiveSessionsDisplay::TopTab,
            chrome_layout: pawsh_ui::ChromeLayoutState::default(),
            tabs: &[],
            active_tab: TabId::new(),
            active_pane: None,
            active_session: None,
            active_cursor: None,
            active_env_style: None,
            all_sessions: &[],
            zoomed_pane: None,
            font_zoom_percent: None,
            window_focused: true,
            viewport_size: size(px(1200.0), px(800.0)),
            active_overlay: None,
            active_popover: None,
            settings_open: false,
            active_settings_tab: None,
            active_settings_sub_section: None,
            settings_highlight_anchor: None,
            mcp_server_enabled: false,
            reduce_motion: true,
            commands: &cmds,
            quick_connect: &[],
            plugin_descriptors: &[],
            services: &services,
        };

        assert_eq!(
            ui.render_titlebar_slot_filtered(TitlebarSlot::Right, &view, &[], &sink)
                .len(),
            2
        );
        assert_eq!(
            ui.render_titlebar_slot_filtered(
                TitlebarSlot::Right,
                &view,
                &[TITLEBAR_BTN_SPLIT_RIGHT.to_string()],
                &sink,
            )
            .len(),
            1
        );
        assert_eq!(
            ui.render_titlebar_slot_filtered(
                TitlebarSlot::Right,
                &view,
                &[TITLEBAR_BTN_SPLIT_DOWN.to_string()],
                &sink,
            )
            .len(),
            1
        );
        assert_eq!(
            ui.render_titlebar_slot_filtered(
                TitlebarSlot::Right,
                &view,
                &[
                    TITLEBAR_BTN_SPLIT_RIGHT.to_string(),
                    TITLEBAR_BTN_SPLIT_DOWN.to_string(),
                ],
                &sink,
            )
            .len(),
            0
        );
    }
}
