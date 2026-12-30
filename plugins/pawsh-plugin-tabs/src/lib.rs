//! Chrome-like Tab Management plugin (`pawsh.tabs`) for Pawsh.
//!
//! Combines:
//! 1. Right-click tab & group context menus (Rename, Tab Color, Session Watermark, Pin/Unpin,
//!    Duplicate, Group operations, Close Others / Close Right).
//! 2. Edge-triggered unfocused tab update hints (via `HookFlags::ON_OUTPUT_BURST`) rolled up onto
//!    collapsed group chips and sidebar tree rows.
//! 3. Colored collapsible Chrome-like tab groups + standalone Left Tabs Tree Sidebar +
//!    `TabOrganizationProvider` service for decoupled SSH sidebar tree view integration.
//! 4. GPUI 0.3 drag-and-drop tab & group reordering with zero-relayout FLIP spring animations.

pub mod animation;
pub mod config;
pub mod context_menu;
pub mod i18n;
pub mod service;
pub mod settings;
pub mod sidebar;
pub mod state;
pub mod tab_strip;

pub use config::{TAB_COLOR_PRESETS, TabColorPreset, TabsConfig, UpdateHintStyle};
pub use service::TabsOrganizationService;
pub use state::{
    ContextMenuState, DragDropIndicator, GroupDropTarget, RenameDialogState, RenameTarget,
    TabDragPayload, TabGroup, TabsMessage, TabsState, WatermarkDialogState, WatermarkField,
};

use animation::TabMotionState;
use gpui_kit::{
    AnyElement, App, InteractiveElement, IntoElement, Keystroke, MouseButton, ParentElement,
    Styled, Task, Window, div,
};
use parking_lot::RwLock;
use pawsh_core::{PluginId, SessionId, SessionWatermark, TabId, format_hex_color, parse_hex_color};
use pawsh_plugin_api::{
    CommandId, CommandSpec, HookFlags, HostAction, HostEvent, KeybindingSpec, OverlayId,
    PawshPlugin, PluginActions, PluginActivateContext, PluginCapabilities, PluginCategory,
    PluginDeactivateContext, PluginInitContext, PluginManifest, PluginResult, SettingsSearchItem,
    SettingsTabDescriptor, TabOrganizationProvider, TitlebarButtonDescriptor, TitlebarSlot,
};
use pawsh_ui::components::{
    ButtonVariant, DrawerContainer, DrawerDock, IconButton, TextEditOutcome, TextEditState,
};
use pawsh_ui::{
    BASE_UI_REM_PX, HostActionSink, ICON_TOOLBAR, IconName, SidebarRenderOutput, UiPlugin,
    WorkspaceRenderView,
};
use std::any::Any;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

pub const PLUGIN_ID: &str = "pawsh.tabs";
pub(crate) const ACTIONS: PluginActions = PluginActions::new(PLUGIN_ID);
pub const TAB_SETTINGS_SLUG: &str = "tabs";

pub const OVERLAY_CONTEXT_MENU: &str = "pawsh.tabs.context_menu";
pub const OVERLAY_GROUP_MENU: &str = "pawsh.tabs.group_menu";
pub const OVERLAY_RENAME_MODAL: &str = "pawsh.tabs.rename_modal";
pub const OVERLAY_WATERMARK_MODAL: &str = "pawsh.tabs.watermark_modal";

pub const CMD_TOGGLE_SIDEBAR: &str = "tabs.toggle_sidebar";
pub const CMD_OPEN_SIDEBAR: &str = "tabs.open_sidebar";
pub const CMD_PIN_ACTIVE: &str = "tabs.pin_active";
pub const CMD_RENAME_ACTIVE: &str = "tabs.rename_active";
pub const CMD_NEW_GROUP_ACTIVE: &str = "tabs.new_group_active";
pub const CMD_TOGGLE_WATERMARK_ACTIVE: &str = "tabs.toggle_watermark_active";
pub const CMD_REOPEN_CLOSED: &str = "tabs.reopen_closed";
pub const CMD_DETACH_TAB: &str = "tabs.detach_to_window";
pub const CMD_OPEN_SETTINGS: &str = "tabs.open_settings";

pub const ICON_TAB_PIN: &str = "icons/pawsh-tabs-pin.svg";
pub const ICON_TAB_TREE: &str = "icons/pawsh-tabs-tree.svg";
pub const ICON_TAB_WATERMARK: &str = "icons/pawsh-tabs-watermark.svg";

const SVG_TAB_PIN: &[u8] = IconName::Pin.svg_bytes();
const SVG_TAB_TREE: &[u8] = IconName::ListTree.svg_bytes();
const SVG_TAB_WATERMARK: &[u8] = IconName::Stamp.svg_bytes();

const CAPABILITIES: PluginCapabilities = PluginCapabilities::TITLEBAR_UI
    .union(PluginCapabilities::SIDEBAR_UI)
    .union(PluginCapabilities::OVERLAY_UI)
    .union(PluginCapabilities::SETTINGS_UI)
    .union(PluginCapabilities::SESSION_HOOKS)
    .union(PluginCapabilities::COMMANDS)
    .union(PluginCapabilities::KEYBINDINGS)
    .union(PluginCapabilities::CONFIG_STORAGE)
    .union(PluginCapabilities::SERVICES);

const SUBSCRIBED_HOOKS: HookFlags = HookFlags::ON_OUTPUT_BURST
    .union(HookFlags::ON_ACTIVE_TAB_CHANGED)
    .union(HookFlags::ON_TAB_LIFECYCLE)
    .union(HookFlags::ON_SESSION_CLOSED)
    .union(HookFlags::ON_TERMINAL_PROGRESS)
    .union(HookFlags::ON_LOCALE_CHANGED);

/// Constructs the paired zero-UI (`PawshPlugin`) and GPUI 0.3 (`UiPlugin`) instances for `pawsh.tabs`.
pub fn create_plugin() -> (Box<dyn PawshPlugin>, Box<dyn UiPlugin>) {
    let shared = Arc::new(RwLock::new(TabsState::default()));
    (
        Box::new(TabsPlugin {
            shared: Arc::clone(&shared),
        }),
        Box::new(TabsUiPlugin {
            shared,
            motion_state: TabMotionState::new(),
            drag_clear_task: None,
            drag_watcher_active: Arc::new(AtomicBool::new(false)),
            last_sink: None,
        }),
    )
}

/// Zero-UI lifecycle plugin registering i18n bundles, SVG icons, commands, keybindings,
/// lifecycle hooks, and the cross-plugin [`TabOrganizationProvider`] service.
pub struct TabsPlugin {
    shared: Arc<RwLock<TabsState>>,
}

impl PawshPlugin for TabsPlugin {
    fn manifest(&self) -> PluginManifest {
        PluginManifest {
            id: PluginId::from(PLUGIN_ID),
            name: "Enhanced Tabs & Groups",
            version: env!("CARGO_PKG_VERSION"),
            description: "Tab context menus (rename, color, per-session watermark, pin), unfocused update hints, Chrome-like tab groups, left tree sidebar, and spring drag-and-drop tab reordering.",
            author: "Pawsh",
            category: PluginCategory::Navigation,
            capabilities: CAPABILITIES,
            optional_dependencies: &[],
            enabled_by_default: true,
        }
    }

    fn init(&mut self, ctx: &mut PluginInitContext<'_>) -> PluginResult<()> {
        ctx.register_translations(i18n::BUNDLES);
        ctx.register_svg_asset(ICON_TAB_PIN, SVG_TAB_PIN);
        ctx.register_svg_asset(ICON_TAB_TREE, SVG_TAB_TREE);
        ctx.register_svg_asset(ICON_TAB_WATERMARK, SVG_TAB_WATERMARK);
        Ok(())
    }

    fn activate(&mut self, ctx: &mut PluginActivateContext<'_>) -> PluginResult<()> {
        self.shared.write().activate_with(ctx.raw_config());
        ctx.subscribe_hooks(SUBSCRIBED_HOOKS)?;

        let provider: Arc<dyn TabOrganizationProvider> =
            Arc::new(TabsOrganizationService::new(Arc::clone(&self.shared)));
        ctx.register_service::<Arc<dyn TabOrganizationProvider>>(Arc::new(provider))?;

        ctx.register_command(
            CommandSpec::new(CMD_TOGGLE_SIDEBAR, PLUGIN_ID, "Toggle Tabs Tree Sidebar")
                .with_description("Show or hide the collapsible Tabs & Groups tree sidebar")
                .with_category("Navigation")
                .with_icon(IconName::ListTree.asset_path())
                .with_keybinding(KeybindingSpec::new("cmd-alt-b", "alt-shift-b"))
                .with_shortcut_hints("⌘⌥B", "Alt+Shift+B"),
        )?;

        ctx.register_command(
            CommandSpec::new(CMD_PIN_ACTIVE, PLUGIN_ID, "Pin or Unpin Active Tab")
                .with_description("Pin the focused tab to the left zone or unpin it")
                .with_category("Navigation")
                .with_icon(IconName::Pin.asset_path())
                .with_keybinding(KeybindingSpec::new("alt-shift-p", "alt-shift-p"))
                .with_shortcut_hints("⌥⇧P", "Alt+Shift+P"),
        )?;

        ctx.register_command(
            CommandSpec::new(CMD_RENAME_ACTIVE, PLUGIN_ID, "Rename Active Tab")
                .with_description("Set a custom display title for the focused tab")
                .with_category("Navigation")
                .with_icon(IconName::Edit.asset_path()),
        )?;

        ctx.register_command(
            CommandSpec::new(
                CMD_NEW_GROUP_ACTIVE,
                PLUGIN_ID,
                "Add Active Tab to New Group",
            )
            .with_description("Create a colored Chrome-like tab group for the focused tab")
            .with_category("Navigation")
            .with_icon(IconName::FolderPlus.asset_path()),
        )?;

        ctx.register_command(
            CommandSpec::new(
                CMD_TOGGLE_WATERMARK_ACTIVE,
                PLUGIN_ID,
                "Toggle Session Watermark",
            )
            .with_description(
                "Enable or disable the subtle background watermark for the focused session",
            )
            .with_category("Appearance")
            .with_icon(IconName::Stamp.asset_path()),
        )?;

        ctx.register_command(
            CommandSpec::new(CMD_REOPEN_CLOSED, PLUGIN_ID, "Reopen Closed Tab")
                .with_description(
                    "Restore the most recently closed terminal tab and its split layout",
                )
                .with_category("Navigation")
                .with_icon(IconName::RotateCcw.asset_path()),
        )?;

        ctx.register_command(
            CommandSpec::new(CMD_DETACH_TAB, PLUGIN_ID, "Move Tab to New Window")
                .with_description("Tear off the active tab into an independent Pawsh window without terminating sessions")
                .with_category("Navigation")
                .with_icon(IconName::ExternalLink.asset_path()),
        )?;

        ctx.register_command(
            CommandSpec::new(CMD_OPEN_SETTINGS, PLUGIN_ID, "Open Tabs Settings")
                .with_description("Configure tab update hints, animations, and default watermarks")
                .with_category("Navigation")
                .with_icon(IconName::Sliders.asset_path()),
        )?;

        Ok(())
    }

    fn deactivate(&mut self, _ctx: &mut PluginDeactivateContext) -> PluginResult<()> {
        self.shared.write().deactivate();
        Ok(())
    }

    fn on_config_changed(&mut self, config: &toml::Value) {
        self.shared.write().config = TabsConfig::from_toml(Some(config));
    }

    fn on_host_event(&mut self, event: &HostEvent) -> Vec<HostAction> {
        match event {
            HostEvent::LocaleChanged(_) => vec![HostAction::NotifyPluginUi],
            _ => Vec::new(),
        }
    }
}

struct DragWatcherGuard(Arc<AtomicBool>);

impl Drop for DragWatcherGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// GPUI 0.3 UI companion plugin for `pawsh.tabs`.
pub struct TabsUiPlugin {
    shared: Arc<RwLock<TabsState>>,
    motion_state: TabMotionState,
    drag_clear_task: Option<Task<()>>,
    drag_watcher_active: Arc<AtomicBool>,
    last_sink: Option<HostActionSink>,
}

impl TabsUiPlugin {
    fn ensure_drag_cancel_watcher(&mut self, window: &Window, cx: &App) {
        if self
            .drag_watcher_active
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        let shared = Arc::clone(&self.shared);
        let guard = DragWatcherGuard(Arc::clone(&self.drag_watcher_active));
        self.drag_clear_task = Some(window.spawn(cx, async move |cx| {
            let _guard = guard;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(120))
                    .await;
                {
                    let st = shared.read();
                    if st.drag_indicator.is_none() && st.active_drag_tab.is_none() {
                        break;
                    }
                }
                let stop = cx
                    .update(|window, cx| {
                        if cx.has_active_drag() {
                            false
                        } else {
                            let had_ind = {
                                let mut st = shared.write();
                                let had_ind = st.drag_indicator.take().is_some();
                                let _ = st.active_drag_tab.take();
                                had_ind
                            };
                            if had_ind {
                                window.refresh();
                            }
                            true
                        }
                    })
                    .unwrap_or(true);
                if stop {
                    break;
                }
            }
        }));
    }

    /// Pure message processor callable from GPUI `handle_message` and headless unit tests.
    pub fn process_message(&self, msg: TabsMessage) -> Vec<HostAction> {
        let mut st = self.shared.write();
        match msg {
            TabsMessage::ToggleSidebar => {
                st.sidebar_open = !st.sidebar_open;
                vec![HostAction::NotifyPluginUi]
            }
            TabsMessage::SetAllGroupsCollapsed(collapsed) => {
                st.set_all_groups_collapsed(collapsed);
                vec![HostAction::NotifyPluginUi]
            }
            TabsMessage::CreateGroupForActiveTab => {
                let Some(active) = st.active_tab else {
                    return Vec::new();
                };
                let order = st.known_tab_order.clone();
                let (_, next_order) = st.create_group_with_tab(active, None, None, &order);
                vec![
                    HostAction::ReorderTabs(next_order),
                    HostAction::NotifyPluginUi,
                ]
            }
            TabsMessage::OpenTabContextMenu {
                tab_id,
                session_id,
                anchor_x,
                anchor_y,
            } => {
                st.context_menu = Some(ContextMenuState::Tab {
                    tab_id,
                    session_id,
                    anchor_x,
                    anchor_y,
                });
                vec![
                    ACTIONS.open_popover(OVERLAY_CONTEXT_MENU),
                    HostAction::NotifyPluginUi,
                ]
            }
            TabsMessage::OpenGroupContextMenu {
                group_id,
                anchor_x,
                anchor_y,
            } => {
                st.context_menu = Some(ContextMenuState::Group {
                    group_id,
                    anchor_x,
                    anchor_y,
                });
                vec![
                    ACTIONS.open_popover(OVERLAY_GROUP_MENU),
                    HostAction::NotifyPluginUi,
                ]
            }
            TabsMessage::DismissContextMenu => {
                st.context_menu = None;
                vec![HostAction::ClosePopover, HostAction::NotifyPluginUi]
            }
            TabsMessage::TogglePinTab(tab_id) => {
                st.context_menu = None;
                let order = st.known_tab_order.clone();
                let next_order = st.toggle_pin_tab(tab_id, &order);
                vec![
                    HostAction::ClosePopover,
                    HostAction::ReorderTabs(next_order),
                    HostAction::NotifyPluginUi,
                ]
            }
            TabsMessage::SetTabColor { tab_id, color } => {
                st.context_menu = None;
                vec![
                    HostAction::ClosePopover,
                    HostAction::SetTabColor { tab_id, color },
                    HostAction::NotifyPluginUi,
                ]
            }
            TabsMessage::ResetTabTitle(tab_id) => {
                st.context_menu = None;
                vec![
                    HostAction::ClosePopover,
                    HostAction::SetTabTitle {
                        tab_id,
                        title: None,
                    },
                    HostAction::NotifyPluginUi,
                ]
            }
            TabsMessage::DuplicateTab(tab_id) => {
                st.context_menu = None;
                vec![HostAction::ClosePopover, HostAction::DuplicateTab(tab_id)]
            }
            TabsMessage::DetachTabToNewWindow(tab_id) => {
                st.context_menu = None;
                vec![
                    HostAction::ClosePopover,
                    HostAction::invoke_command(format!("core.tabs.detach:{tab_id}")),
                    HostAction::NotifyPluginUi,
                ]
            }
            TabsMessage::MoveTabToWindow {
                tab_id,
                target_window_id,
            } => {
                st.context_menu = None;
                vec![
                    HostAction::ClosePopover,
                    HostAction::invoke_command(format!(
                        "core.tabs.move_to_window:{tab_id}:{target_window_id}"
                    )),
                    HostAction::NotifyPluginUi,
                ]
            }
            TabsMessage::ReopenClosedTab => {
                st.context_menu = None;
                vec![
                    HostAction::ClosePopover,
                    HostAction::invoke_command("core.reopen_closed_tab"),
                    HostAction::NotifyPluginUi,
                ]
            }
            TabsMessage::CloseOtherTabs(tab_id) => {
                st.context_menu = None;
                let to_close = st.close_other_tabs(tab_id, &st.known_tab_order);
                vec![HostAction::ClosePopover, HostAction::CloseTabs(to_close)]
            }
            TabsMessage::CloseTabsToRight(tab_id) => {
                st.context_menu = None;
                let to_close = st.close_tabs_to_right(tab_id, &st.known_tab_order);
                vec![HostAction::ClosePopover, HostAction::CloseTabs(to_close)]
            }
            TabsMessage::CreateGroupWithTab(tab_id) => {
                st.context_menu = None;
                let order = st.known_tab_order.clone();
                let (_, next_order) = st.create_group_with_tab(tab_id, None, None, &order);
                vec![
                    HostAction::ClosePopover,
                    HostAction::ReorderTabs(next_order),
                    HostAction::NotifyPluginUi,
                ]
            }
            TabsMessage::AssignTabToGroup { tab_id, group_id } => {
                st.context_menu = None;
                let order = st.known_tab_order.clone();
                let next_order = st.assign_tab_to_group(tab_id, group_id, &order);
                vec![
                    HostAction::ClosePopover,
                    HostAction::ReorderTabs(next_order),
                    HostAction::NotifyPluginUi,
                ]
            }
            TabsMessage::RemoveTabFromGroup(tab_id) => {
                st.context_menu = None;
                let order = st.known_tab_order.clone();
                let next_order = st.ungroup_tab(tab_id, &order);
                vec![
                    HostAction::ClosePopover,
                    HostAction::ReorderTabs(next_order),
                    HostAction::NotifyPluginUi,
                ]
            }
            TabsMessage::ToggleGroupCollapsed(group_id) => {
                st.context_menu = None;
                st.toggle_group_collapsed(group_id);
                vec![HostAction::ClosePopover, HostAction::NotifyPluginUi]
            }
            TabsMessage::SetGroupColor { group_id, color } => {
                st.context_menu = None;
                if let Some(group) = st.group_by_id_mut(group_id) {
                    group.color = color;
                }
                vec![HostAction::ClosePopover, HostAction::NotifyPluginUi]
            }
            TabsMessage::UngroupAll(group_id) => {
                st.context_menu = None;
                st.ungroup_all(group_id);
                vec![HostAction::ClosePopover, HostAction::NotifyPluginUi]
            }
            TabsMessage::CloseGroup(group_id) => {
                st.context_menu = None;
                let to_close = st.close_group_tabs(group_id, &st.known_tab_order);
                vec![HostAction::ClosePopover, HostAction::CloseTabs(to_close)]
            }
            TabsMessage::OpenRenameTab {
                tab_id,
                current_title,
                has_custom_title,
            } => {
                st.context_menu = None;
                let mut input = TextEditState::new(current_title);
                input.select_all();
                st.rename_dialog = Some(RenameDialogState {
                    target: RenameTarget::Tab(tab_id),
                    input,
                    has_custom_title,
                });
                vec![
                    HostAction::ClosePopover,
                    ACTIONS.open_overlay(OVERLAY_RENAME_MODAL),
                    HostAction::NotifyPluginUi,
                ]
            }
            TabsMessage::OpenRenameGroup(group_id) => {
                st.context_menu = None;
                let name = st
                    .group_by_id(group_id)
                    .map_or_else(|| format!("Group {group_id}"), |g| g.name.clone());
                let mut input = TextEditState::new(name);
                input.select_all();
                st.rename_dialog = Some(RenameDialogState {
                    target: RenameTarget::Group(group_id),
                    input,
                    has_custom_title: false,
                });
                vec![
                    HostAction::ClosePopover,
                    ACTIONS.open_overlay(OVERLAY_RENAME_MODAL),
                    HostAction::NotifyPluginUi,
                ]
            }
            TabsMessage::OpenCustomTabColor {
                tab_id,
                current_color,
            } => {
                st.context_menu = None;
                let mut input =
                    TextEditState::new(current_color.unwrap_or_else(|| "#3B82F6".to_string()));
                input.select_all();
                st.rename_dialog = Some(RenameDialogState {
                    target: RenameTarget::TabCustomColor(tab_id),
                    input,
                    has_custom_title: false,
                });
                vec![
                    HostAction::ClosePopover,
                    ACTIONS.open_overlay(OVERLAY_RENAME_MODAL),
                    HostAction::NotifyPluginUi,
                ]
            }
            TabsMessage::OpenCustomGroupColor(group_id) => {
                st.context_menu = None;
                let hex = st
                    .group_by_id(group_id)
                    .map_or_else(|| "#3B82F6".to_string(), |g| g.color.clone());
                let mut input = TextEditState::new(hex);
                input.select_all();
                st.rename_dialog = Some(RenameDialogState {
                    target: RenameTarget::GroupCustomColor(group_id),
                    input,
                    has_custom_title: false,
                });
                vec![
                    HostAction::ClosePopover,
                    ACTIONS.open_overlay(OVERLAY_RENAME_MODAL),
                    HostAction::NotifyPluginUi,
                ]
            }
            TabsMessage::SetRenameSelection { anchor, cursor } => {
                if let Some(dialog) = st.rename_dialog.as_mut() {
                    dialog.input.set_selection(anchor, cursor);
                }
                vec![HostAction::NotifyPluginUi]
            }
            TabsMessage::CommitRenameModal => Self::commit_rename_locked(&mut st),
            TabsMessage::ResetRenameTabTitle => {
                if let Some(dialog) = st.rename_dialog.take()
                    && let RenameTarget::Tab(tab_id) = dialog.target
                {
                    return vec![
                        HostAction::SetTabTitle {
                            tab_id,
                            title: None,
                        },
                        HostAction::CloseOverlay,
                        HostAction::NotifyPluginUi,
                    ];
                }
                vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi]
            }
            TabsMessage::CancelRenameModal => {
                st.rename_dialog = None;
                vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi]
            }
            TabsMessage::QuickToggleWatermark {
                tab_id,
                session_id,
                fallback_title,
            } => {
                st.context_menu = None;
                st.quick_toggle_watermark(tab_id, session_id, &fallback_title);
                vec![
                    HostAction::ClosePopover,
                    HostAction::RefreshSessionVisuals,
                    HostAction::NotifyPluginUi,
                ]
            }
            TabsMessage::OpenWatermarkModal {
                tab_id,
                session_id,
                fallback_title,
            } => {
                st.context_menu = None;
                let existing = session_id
                    .and_then(|sid| st.resolve_watermark(tab_id, sid))
                    .or_else(|| {
                        st.tab_watermarks
                            .get(&tab_id)
                            .map(SessionWatermark::clamped)
                    });
                let (enabled, text, selected_color, opacity, font_scale) = match existing {
                    Some(wm) => (
                        wm.enabled,
                        if wm.text.is_empty() {
                            fallback_title
                        } else {
                            wm.text
                        },
                        wm.color.map(format_hex_color),
                        wm.opacity,
                        wm.font_scale,
                    ),
                    None => (
                        true,
                        fallback_title,
                        st.config.default_watermark_color.clone(),
                        st.config.default_watermark_opacity,
                        st.config.default_watermark_scale,
                    ),
                };
                let mut text_input = TextEditState::new(text);
                text_input.select_all();
                let color_hex_input =
                    TextEditState::new(selected_color.clone().unwrap_or_default());
                st.watermark_dialog = Some(WatermarkDialogState {
                    tab_id,
                    session_id,
                    enabled,
                    text_input,
                    color_hex_input,
                    selected_color,
                    opacity,
                    font_scale,
                    focused_field: WatermarkField::Text,
                });
                vec![
                    HostAction::ClosePopover,
                    ACTIONS.open_overlay(OVERLAY_WATERMARK_MODAL),
                    HostAction::NotifyPluginUi,
                ]
            }
            TabsMessage::SetWatermarkModalEnabled(enabled) => {
                if let Some(dialog) = st.watermark_dialog.as_mut() {
                    dialog.enabled = enabled;
                }
                vec![HostAction::NotifyPluginUi]
            }
            TabsMessage::SetWatermarkModalColor(color) => {
                if let Some(dialog) = st.watermark_dialog.as_mut() {
                    dialog.selected_color.clone_from(&color);
                    dialog.color_hex_input = TextEditState::new(color.unwrap_or_default());
                }
                vec![HostAction::NotifyPluginUi]
            }
            TabsMessage::SetWatermarkModalOpacity(opacity) => {
                if let Some(dialog) = st.watermark_dialog.as_mut() {
                    dialog.opacity = opacity.clamp(0.0, SessionWatermark::MAX_OPACITY);
                }
                vec![HostAction::NotifyPluginUi]
            }
            TabsMessage::SetWatermarkModalScale(scale) => {
                if let Some(dialog) = st.watermark_dialog.as_mut() {
                    dialog.font_scale = scale.clamp(
                        SessionWatermark::MIN_FONT_SCALE,
                        SessionWatermark::MAX_FONT_SCALE,
                    );
                }
                vec![HostAction::NotifyPluginUi]
            }
            TabsMessage::FocusWatermarkField(field) => {
                if let Some(dialog) = st.watermark_dialog.as_mut() {
                    dialog.focused_field = field;
                }
                vec![HostAction::NotifyPluginUi]
            }
            TabsMessage::SetWatermarkSelection {
                field,
                anchor,
                cursor,
            } => {
                if let Some(dialog) = st.watermark_dialog.as_mut() {
                    dialog.focused_field = field;
                    dialog.active_input_mut().set_selection(anchor, cursor);
                }
                vec![HostAction::NotifyPluginUi]
            }
            TabsMessage::CommitWatermarkModal => Self::commit_watermark_locked(&mut st),
            TabsMessage::ClearWatermarkOverride => {
                if let Some(dialog) = st.watermark_dialog.take() {
                    st.clear_watermark(dialog.tab_id, dialog.session_id);
                }
                vec![
                    HostAction::CloseOverlay,
                    HostAction::RefreshSessionVisuals,
                    HostAction::NotifyPluginUi,
                ]
            }
            TabsMessage::CancelWatermarkModal => {
                st.watermark_dialog = None;
                vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi]
            }
            TabsMessage::SetDragIndicator(indicator) => {
                if st.drag_indicator == indicator {
                    return Vec::new();
                }
                st.drag_indicator = indicator;
                vec![HostAction::NotifyPluginUi]
            }
            TabsMessage::StartTabDrag {
                source_window_id,
                tab_id,
            } => {
                st.active_drag_tab = Some((source_window_id, tab_id));
                Vec::new()
            }
            TabsMessage::DropOnTab {
                payload,
                target_window_id,
                target_tab_id,
                place_after,
            } => {
                let effective_after = match st.drag_indicator {
                    Some(DragDropIndicator::BeforeTab(tid)) if tid == target_tab_id => false,
                    Some(DragDropIndicator::AfterTab(tid)) if tid == target_tab_id => true,
                    _ => place_after,
                };
                st.drag_indicator = None;
                st.active_drag_tab = None;
                if let TabDragPayload::Tab {
                    source_window_id,
                    tab_id,
                    ..
                } = &payload
                    && *source_window_id != target_window_id
                {
                    return vec![
                        HostAction::invoke_command(format!(
                            "core.tabs.adopt:{source_window_id}:{tab_id}:{target_tab_id}:{}",
                            usize::from(effective_after),
                        )),
                        HostAction::NotifyPluginUi,
                    ];
                }
                if let TabDragPayload::Pane {
                    source_window_id,
                    pane_id,
                    ..
                } = payload
                {
                    if source_window_id == target_window_id {
                        return vec![
                            HostAction::BreakPaneToTab {
                                pane_id,
                                target_tab_id: Some(target_tab_id),
                                place_after: effective_after,
                            },
                            HostAction::NotifyPluginUi,
                        ];
                    }
                    return vec![HostAction::NotifyPluginUi];
                }
                let order = st.known_tab_order.clone();
                let next_order = match payload {
                    TabDragPayload::Tab { tab_id, .. } => {
                        st.drop_tab_relative(tab_id, target_tab_id, effective_after, &order)
                    }
                    TabDragPayload::Group { group_id, .. } => st.drop_group_relative(
                        group_id,
                        GroupDropTarget::Tab(target_tab_id),
                        effective_after,
                        &order,
                    ),
                    TabDragPayload::Pane { .. } => order,
                };
                vec![
                    HostAction::ReorderTabs(next_order),
                    HostAction::NotifyPluginUi,
                ]
            }
            TabsMessage::DropOnGroup {
                payload,
                target_window_id,
                target_group_id,
                place_after,
            } => {
                let effective_after = match st.drag_indicator {
                    Some(DragDropIndicator::BeforeGroup(gid)) if gid == target_group_id => false,
                    Some(DragDropIndicator::AfterGroup(gid)) if gid == target_group_id => true,
                    _ => place_after,
                };
                st.drag_indicator = None;
                st.active_drag_tab = None;
                if let TabDragPayload::Tab {
                    source_window_id,
                    tab_id,
                    ..
                } = &payload
                    && *source_window_id != target_window_id
                {
                    return vec![
                        HostAction::invoke_command(format!(
                            "core.tabs.adopt:{source_window_id}:{tab_id}:none:1",
                        )),
                        HostAction::NotifyPluginUi,
                    ];
                }
                if let TabDragPayload::Pane {
                    source_window_id,
                    pane_id,
                    ..
                } = payload
                {
                    if source_window_id == target_window_id {
                        let members = st.group_member_tabs(target_group_id, &st.known_tab_order);
                        let anchor = if effective_after {
                            members.last().copied()
                        } else {
                            members.first().copied()
                        };
                        return vec![
                            HostAction::BreakPaneToTab {
                                pane_id,
                                target_tab_id: anchor,
                                place_after: effective_after,
                            },
                            HostAction::NotifyPluginUi,
                        ];
                    }
                    return vec![HostAction::NotifyPluginUi];
                }
                let order = st.known_tab_order.clone();
                let next_order = match payload {
                    TabDragPayload::Tab { tab_id, .. } => {
                        st.drop_tab_into_group(tab_id, target_group_id, &order)
                    }
                    TabDragPayload::Group { group_id, .. } => st.drop_group_relative(
                        group_id,
                        GroupDropTarget::Group(target_group_id),
                        effective_after,
                        &order,
                    ),
                    TabDragPayload::Pane { .. } => order,
                };
                vec![
                    HostAction::ReorderTabs(next_order),
                    HostAction::NotifyPluginUi,
                ]
            }
            TabsMessage::DropOnStrip {
                payload,
                target_window_id,
            } => {
                st.drag_indicator = None;
                st.active_drag_tab = None;
                match payload {
                    TabDragPayload::Tab {
                        source_window_id,
                        tab_id,
                        ..
                    } if source_window_id != target_window_id => {
                        return vec![
                            HostAction::invoke_command(format!(
                                "core.tabs.adopt:{source_window_id}:{tab_id}:none:1",
                            )),
                            HostAction::NotifyPluginUi,
                        ];
                    }
                    TabDragPayload::Tab { tab_id, .. } => {
                        if let Some(&last_tab_id) = st.known_tab_order.last()
                            && last_tab_id != tab_id
                        {
                            let order = st.known_tab_order.clone();
                            let next_order =
                                st.drop_tab_relative(tab_id, last_tab_id, true, &order);
                            return vec![
                                HostAction::ReorderTabs(next_order),
                                HostAction::NotifyPluginUi,
                            ];
                        }
                    }
                    TabDragPayload::Group { group_id, .. } => {
                        if let Some(&last_tab_id) = st.known_tab_order.last() {
                            let order = st.known_tab_order.clone();
                            let next_order = st.drop_group_relative(
                                group_id,
                                GroupDropTarget::Tab(last_tab_id),
                                true,
                                &order,
                            );
                            return vec![
                                HostAction::ReorderTabs(next_order),
                                HostAction::NotifyPluginUi,
                            ];
                        }
                    }
                    TabDragPayload::Pane {
                        source_window_id,
                        pane_id,
                        ..
                    } if source_window_id == target_window_id => {
                        return vec![
                            HostAction::BreakPaneToTab {
                                pane_id,
                                target_tab_id: None,
                                place_after: true,
                            },
                            HostAction::NotifyPluginUi,
                        ];
                    }
                    TabDragPayload::Pane { .. } => {}
                }
                vec![HostAction::NotifyPluginUi]
            }
            TabsMessage::SetUpdateHintStyle(style) => {
                st.config.update_hint_style = style;
                if !style.is_enabled() {
                    st.unread_tabs.clear();
                    st.unread_sessions.clear();
                }
                ACTIONS.save_config_and_notify(st.config.to_toml())
            }
            TabsMessage::SetAnimateTabs(animate) => {
                st.config.animate_tabs = animate;
                ACTIONS.save_config_and_notify(st.config.to_toml())
            }
            TabsMessage::SetCompactPinnedTabs(compact) => {
                st.config.compact_pinned_tabs = compact;
                ACTIONS.save_config_and_notify(st.config.to_toml())
            }
            TabsMessage::SetShowSidebarButton(show) => {
                st.config.show_sidebar_button = show;
                ACTIONS.save_config_and_notify(st.config.to_toml())
            }
            TabsMessage::SetSidebarOpenByDefault(open_default) => {
                st.config.sidebar_open_by_default = open_default;
                ACTIONS.save_config_and_notify(st.config.to_toml())
            }
            TabsMessage::SetDefaultWatermarkOpacity(opacity) => {
                st.config.default_watermark_opacity = opacity;
                st.config = st.config.clamped();
                ACTIONS.save_config_and_notify(st.config.to_toml())
            }
            TabsMessage::SetDefaultWatermarkScale(scale) => {
                st.config.default_watermark_scale = scale;
                st.config = st.config.clamped();
                ACTIONS.save_config_and_notify(st.config.to_toml())
            }
            TabsMessage::SetDefaultWatermarkColor(color) => {
                st.config.default_watermark_color = color;
                st.config = st.config.clamped();
                ACTIONS.save_config_and_notify(st.config.to_toml())
            }
            TabsMessage::ResetDefaults => {
                st.config = TabsConfig::default();
                ACTIONS.save_config_and_notify(st.config.to_toml())
            }
        }
    }

    fn commit_rename_locked(st: &mut TabsState) -> Vec<HostAction> {
        let Some(dialog) = st.rename_dialog.take() else {
            return vec![HostAction::CloseOverlay];
        };
        let text = dialog.input.text().trim().to_string();
        match dialog.target {
            RenameTarget::Tab(tab_id) => vec![
                HostAction::SetTabTitle {
                    tab_id,
                    title: (!text.is_empty()).then_some(text),
                },
                HostAction::CloseOverlay,
                HostAction::NotifyPluginUi,
            ],
            RenameTarget::Group(group_id) => {
                if let Some(group) = st.group_by_id_mut(group_id) {
                    group.name = if text.is_empty() {
                        format!("Group {group_id}")
                    } else {
                        text
                    };
                }
                vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi]
            }
            RenameTarget::TabCustomColor(tab_id) => {
                let normalized = parse_hex_color(&text).ok().map(format_hex_color);
                if let Some(hex) = normalized {
                    vec![
                        HostAction::SetTabColor {
                            tab_id,
                            color: Some(hex),
                        },
                        HostAction::CloseOverlay,
                        HostAction::NotifyPluginUi,
                    ]
                } else {
                    vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi]
                }
            }
            RenameTarget::GroupCustomColor(group_id) => {
                if let Ok(rgb) = parse_hex_color(&text)
                    && let Some(group) = st.group_by_id_mut(group_id)
                {
                    group.color = format_hex_color(rgb);
                }
                vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi]
            }
        }
    }

    fn commit_watermark_locked(st: &mut TabsState) -> Vec<HostAction> {
        let Some(dialog) = st.watermark_dialog.take() else {
            return vec![HostAction::CloseOverlay];
        };
        let wm = dialog.to_watermark();
        st.set_watermark(dialog.tab_id, dialog.session_id, &wm);
        vec![
            HostAction::CloseOverlay,
            HostAction::RefreshSessionVisuals,
            HostAction::NotifyPluginUi,
        ]
    }

    fn active_modal_input<'a>(
        st: &'a TabsState,
        active_overlay: Option<&OverlayId>,
    ) -> Option<&'a TextEditState> {
        match active_overlay.map(OverlayId::as_str) {
            Some(OVERLAY_RENAME_MODAL) => st.rename_dialog.as_ref().map(|d| &d.input),
            Some(OVERLAY_WATERMARK_MODAL) => st
                .watermark_dialog
                .as_ref()
                .map(WatermarkDialogState::active_input),
            _ => None,
        }
    }

    fn active_modal_input_mut<'a>(
        st: &'a mut TabsState,
        active_overlay: Option<&OverlayId>,
    ) -> Option<&'a mut TextEditState> {
        match active_overlay.map(OverlayId::as_str) {
            Some(OVERLAY_RENAME_MODAL) => st.rename_dialog.as_mut().map(|d| &mut d.input),
            Some(OVERLAY_WATERMARK_MODAL) => st
                .watermark_dialog
                .as_mut()
                .map(WatermarkDialogState::active_input_mut),
            _ => None,
        }
    }
}

impl UiPlugin for TabsUiPlugin {
    fn id(&self) -> PluginId {
        ACTIONS.id()
    }

    fn capabilities(&self) -> PluginCapabilities {
        CAPABILITIES
    }

    fn priority(&self) -> i32 {
        35
    }

    fn subscribed_events(&self) -> HookFlags {
        SUBSCRIBED_HOOKS
    }

    fn wants_input(&self, view: &WorkspaceRenderView<'_>) -> bool {
        matches!(
            view.active_overlay.map(OverlayId::as_str),
            Some(OVERLAY_RENAME_MODAL | OVERLAY_WATERMARK_MODAL)
        )
    }

    fn on_activate(
        &mut self,
        config: Option<&toml::Value>,
        _config_root: &Path,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        let mut st = self.shared.write();
        st.activate_with(config);
        self.motion_state
            .sidebar_presence
            .set_immediate(st.sidebar_open);
        vec![HostAction::RefreshSessionVisuals]
    }

    fn on_deactivate(&mut self, _window: &mut Window, _cx: &mut App) -> Vec<HostAction> {
        let had_overlay = {
            let st = self.shared.read();
            st.rename_dialog.is_some() || st.watermark_dialog.is_some()
        };
        let had_popover = self.shared.read().context_menu.is_some();
        self.shared.write().deactivate();
        self.motion_state.reset();
        self.drag_clear_task = None;
        let mut actions = vec![HostAction::RefreshSessionVisuals];
        if had_popover {
            actions.push(HostAction::ClosePopover);
        }
        if had_overlay {
            actions.push(HostAction::CloseOverlay);
        }
        actions
    }

    fn handle_message(
        &mut self,
        msg: Box<dyn Any>,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        let Ok(tab_msg) = msg.downcast::<TabsMessage>() else {
            return Vec::new();
        };
        let arm_watcher = matches!(
            &*tab_msg,
            TabsMessage::SetDragIndicator(Some(_)) | TabsMessage::StartTabDrag { .. }
        );
        let clear_watcher = matches!(
            &*tab_msg,
            TabsMessage::SetDragIndicator(None)
                | TabsMessage::DropOnTab { .. }
                | TabsMessage::DropOnGroup { .. }
                | TabsMessage::DropOnStrip { .. }
        );
        let actions = self.process_message(*tab_msg);
        if clear_watcher {
            self.drag_clear_task = None;
        } else if arm_watcher {
            self.ensure_drag_cancel_watcher(window, cx);
        }
        actions
    }

    fn handle_event(
        &mut self,
        event: &HostEvent,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        match event {
            HostEvent::SessionBackgroundActivity { session_id } => {
                if self.shared.write().mark_session_activity(*session_id) {
                    vec![HostAction::NotifyPluginUi]
                } else {
                    Vec::new()
                }
            }
            HostEvent::ActiveTabChanged(tab_id) => {
                let mut st = self.shared.write();
                st.active_tab = Some(*tab_id);
                st.drag_indicator = None;
                let cleared = st.clear_tab_unread(*tab_id);
                let had_menu = st.context_menu.take().is_some();
                if cleared || had_menu {
                    vec![HostAction::NotifyPluginUi]
                } else {
                    Vec::new()
                }
            }
            HostEvent::TabOpened { tab_id, session_id } => {
                self.shared.write().on_tab_opened(*tab_id, *session_id);
                Vec::new()
            }
            HostEvent::TabClosed { tab_id } => {
                self.shared.write().on_tab_closed(*tab_id);
                vec![HostAction::NotifyPluginUi]
            }
            HostEvent::SessionClosed { session_id } => {
                if self.shared.write().on_session_closed(*session_id) {
                    vec![HostAction::NotifyPluginUi]
                } else {
                    Vec::new()
                }
            }
            HostEvent::TerminalProgressChanged {
                session_id,
                tab_id,
                progress,
                ..
            } => {
                if self
                    .shared
                    .write()
                    .set_progress(*tab_id, *session_id, *progress)
                {
                    vec![HostAction::NotifyPluginUi]
                } else {
                    Vec::new()
                }
            }
            HostEvent::LocaleChanged(_) => vec![HostAction::NotifyPluginUi],
            _ => Vec::new(),
        }
    }

    fn handle_command(
        &mut self,
        command_id: &CommandId,
        view: &WorkspaceRenderView<'_>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        self.shared
            .write()
            .sync_from_workspace(view.tabs, view.active_tab, view.all_sessions);

        match command_id.as_str() {
            CMD_TOGGLE_SIDEBAR => self.process_message(TabsMessage::ToggleSidebar),
            CMD_OPEN_SIDEBAR => {
                let mut st = self.shared.write();
                if st.sidebar_open {
                    Vec::new()
                } else {
                    st.sidebar_open = true;
                    vec![HostAction::NotifyPluginUi]
                }
            }
            CMD_PIN_ACTIVE => self.process_message(TabsMessage::TogglePinTab(view.active_tab)),
            CMD_RENAME_ACTIVE => {
                if let Some(tab) = view.tabs.iter().find(|t| t.id == view.active_tab) {
                    let clean_title = state::strip_running_command_from_title(
                        &tab.title,
                        tab.running_command.as_deref(),
                    );
                    self.process_message(TabsMessage::OpenRenameTab {
                        tab_id: tab.id,
                        current_title: clean_title,
                        has_custom_title: tab.has_custom_title,
                    })
                } else {
                    Vec::new()
                }
            }
            CMD_NEW_GROUP_ACTIVE => self.process_message(TabsMessage::CreateGroupForActiveTab),
            CMD_TOGGLE_WATERMARK_ACTIVE => {
                if let Some(tab) = view.tabs.iter().find(|t| t.id == view.active_tab)
                    && !tab.is_plugin_view
                {
                    self.process_message(TabsMessage::QuickToggleWatermark {
                        tab_id: tab.id,
                        session_id: tab.focused_session_id,
                        fallback_title: tab.title.clone(),
                    })
                } else {
                    Vec::new()
                }
            }
            CMD_REOPEN_CLOSED => self.process_message(TabsMessage::ReopenClosedTab),
            CMD_DETACH_TAB => {
                self.process_message(TabsMessage::DetachTabToNewWindow(view.active_tab))
            }
            CMD_OPEN_SETTINGS => vec![HostAction::open_settings_tab(TAB_SETTINGS_SLUG)],
            _ => Vec::new(),
        }
    }

    fn handle_key_down(
        &mut self,
        keystroke: &Keystroke,
        view: &WorkspaceRenderView<'_>,
        _window: &mut Window,
        cx: &mut App,
    ) -> Option<Vec<HostAction>> {
        let overlay_id = view.active_overlay.map(OverlayId::as_str);
        if !matches!(
            overlay_id,
            Some(OVERLAY_RENAME_MODAL | OVERLAY_WATERMARK_MODAL)
        ) {
            return None;
        }

        let mut st = self.shared.write();
        let key = keystroke.key.as_str();
        let mods = &keystroke.modifiers;
        let has_cmd = mods.control || mods.platform;

        if !has_cmd && !mods.alt && !mods.function && key == "escape" {
            st.rename_dialog = None;
            st.watermark_dialog = None;
            return Some(vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi]);
        }

        if !has_cmd && !mods.alt && !mods.function && key == "enter" {
            return Some(match overlay_id {
                Some(OVERLAY_RENAME_MODAL) => Self::commit_rename_locked(&mut st),
                Some(OVERLAY_WATERMARK_MODAL) => Self::commit_watermark_locked(&mut st),
                _ => vec![HostAction::CloseOverlay],
            });
        }

        if !has_cmd
            && !mods.alt
            && !mods.function
            && key == "tab"
            && overlay_id == Some(OVERLAY_WATERMARK_MODAL)
        {
            if let Some(dialog) = st.watermark_dialog.as_mut() {
                dialog.focused_field = match dialog.focused_field {
                    WatermarkField::Text => WatermarkField::ColorHex,
                    WatermarkField::ColorHex => WatermarkField::Text,
                };
            }
            return Some(vec![HostAction::NotifyPluginUi]);
        }

        let edit = Self::active_modal_input_mut(&mut st, view.active_overlay)?;
        match edit.handle_keystroke(keystroke, cx, false) {
            TextEditOutcome::TextChanged | TextEditOutcome::SelectionChanged => {
                Some(vec![HostAction::NotifyPluginUi])
            }
            TextEditOutcome::Ignored => {
                if !has_cmd && !mods.alt && !mods.function && key == "space" && edit.insert_str(" ")
                {
                    return Some(vec![HostAction::NotifyPluginUi]);
                }
                None
            }
        }
    }

    fn handle_copy(&self, view: &WorkspaceRenderView<'_>) -> Option<String> {
        let st = self.shared.read();
        let edit = Self::active_modal_input(&st, view.active_overlay)?;
        Some(edit.selected_text().unwrap_or("").to_string())
    }

    fn handle_paste(
        &mut self,
        text: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Option<Vec<HostAction>> {
        let mut st = self.shared.write();
        let edit = Self::active_modal_input_mut(&mut st, view.active_overlay)?;
        let sanitized: String = text
            .chars()
            .map(|c| if c == '\n' || c == '\r' { ' ' } else { c })
            .collect();
        edit.insert_single_line(&sanitized);
        Some(vec![HostAction::NotifyPluginUi])
    }

    fn titlebar_buttons(&self) -> Vec<TitlebarButtonDescriptor> {
        vec![TitlebarButtonDescriptor {
            id: "pawsh.tabs.sidebar".to_string(),
            owner: self.id(),
            slot: TitlebarSlot::Left,
            label: i18n::TabsKey::TitlebarSidebarLabel.key().to_string(),
            icon_path: Some(IconName::ListTree.asset_path().to_string()),
        }]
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
        let st = self.shared.read();
        if !st.config.show_sidebar_button {
            return Vec::new();
        }
        let sidebar_open = st.sidebar_open;
        let ct = &view.theme.components;
        let chrome = view.chrome_metrics();
        let motion = view.effective_motion();
        let toggle_sink = Rc::clone(sink);

        let button = div()
            .flex_shrink_0()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                IconButton::new("tabs-titlebar-toggle-tree-sidebar", IconName::ListTree, ct)
                    .variant(ButtonVariant::Ghost)
                    .box_size(chrome.titlebar_btn_box)
                    .icon_size(ICON_TOOLBAR)
                    .active(sidebar_open)
                    .tooltip_with_shortcut(
                        view.msg(i18n::TabsKey::SidebarToggleTooltip),
                        if cfg!(target_os = "macos") {
                            "⌘⌥B"
                        } else {
                            "Alt+Shift+B"
                        },
                    )
                    .motion(motion)
                    .on_click(move |window, cx| {
                        toggle_sink(ACTIONS.message(TabsMessage::ToggleSidebar), window, cx);
                    }),
            )
            .into_any_element();

        vec![button]
    }

    fn provides_tab_strip(&self) -> bool {
        true
    }

    fn render_tab_strip(
        &mut self,
        view: &WorkspaceRenderView<'_>,
        tab_badges: &mut [Vec<AnyElement>],
        window: &Window,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        self.last_sink = Some(Rc::clone(sink));
        self.shared
            .write()
            .sync_from_workspace(view.tabs, view.active_tab, view.all_sessions);
        if !view.active_sessions_display.shows_top_tabs() {
            return None;
        }
        let st = self.shared.read();
        Some(tab_strip::render_enhanced_tab_strip(
            &st,
            &mut self.motion_state,
            view,
            tab_badges,
            window,
            sink,
        ))
    }

    fn render_sidebar(
        &mut self,
        view: &WorkspaceRenderView<'_>,
        window: &Window,
        sink: &HostActionSink,
    ) -> Option<SidebarRenderOutput> {
        let target_open = self.shared.read().sidebar_open;
        self.motion_state.sidebar_presence.sync_policy(view.motion);
        if self.motion_state.sidebar_presence.target_open() != target_open {
            self.motion_state.sidebar_presence.set_open(target_open);
        }

        let _ = self
            .motion_state
            .sidebar_presence
            .tick(window, view.motion, view.reduce_motion);
        if !self.motion_state.sidebar_presence.is_visible() {
            return None;
        }

        self.shared
            .write()
            .sync_from_workspace(view.tabs, view.active_tab, view.all_sessions);
        let st = self.shared.read();
        let desired_width =
            if (st.config.sidebar_width - TabsConfig::DEFAULT_SIDEBAR_WIDTH).abs() < 0.5 {
                view.density().sidebar_default_w
            } else {
                st.config.sidebar_width
            };
        let target_width = (view
            .viewport_metrics()
            .clamp_drawer_width_rems(desired_width, 0.36, TabsConfig::MIN_SIDEBAR_WIDTH)
            .0
            * BASE_UI_REM_PX)
            .clamp(TabsConfig::MIN_SIDEBAR_WIDTH, TabsConfig::MAX_SIDEBAR_WIDTH);

        let panel = sidebar::render_tabs_sidebar(&st, view, sink);
        let is_animating = self.motion_state.sidebar_presence.is_animating();
        let progress = self.motion_state.sidebar_presence.clamped_value();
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

    fn render_overlay(
        &self,
        overlay_id: &OverlayId,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        let st = self.shared.read();
        match overlay_id.as_str() {
            OVERLAY_CONTEXT_MENU | OVERLAY_GROUP_MENU => {
                context_menu::render_context_menu_popover(&st, view, sink)
            }
            OVERLAY_RENAME_MODAL => st
                .rename_dialog
                .as_ref()
                .map(|dialog| context_menu::render_rename_modal(dialog, view, sink)),
            OVERLAY_WATERMARK_MODAL => st
                .watermark_dialog
                .as_ref()
                .map(|dialog| context_menu::render_watermark_modal(dialog, view, sink)),
            _ => None,
        }
    }

    fn settings_tabs(&self) -> Vec<SettingsTabDescriptor> {
        vec![SettingsTabDescriptor {
            id: TAB_SETTINGS_SLUG.to_string(),
            owner: PluginId::from(PLUGIN_ID),
            label: i18n::TabsKey::SettingsTabLabel.key().to_string(),
            icon_path: Some(IconName::PanelTop.asset_path().to_string()),
            priority: 42,
        }]
    }

    fn settings_tab_description(
        &self,
        tab_id: &str,
        _view: &WorkspaceRenderView<'_>,
    ) -> Option<String> {
        (tab_id == TAB_SETTINGS_SLUG)
            .then(|| i18n::TabsKey::SettingsTabDescription.key().to_string())
    }

    fn render_settings_tab(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if tab_id != TAB_SETTINGS_SLUG {
            return None;
        }
        let st = self.shared.read();
        Some(settings::render_settings_tab(&st, view, sink))
    }

    fn settings_search_items(&self, _view: &WorkspaceRenderView<'_>) -> Vec<SettingsSearchItem> {
        use i18n::TabsKey as K;
        vec![
            SettingsSearchItem::new(TAB_SETTINGS_SLUG, K::SettingsHintsTitle.key())
                .with_section(K::SettingsSectionHints.key())
                .with_keywords([
                    K::SettingsHintsOff.key(),
                    K::SettingsHintsDot.key(),
                    K::SettingsHintsRing.key(),
                    K::SettingsHintsBadge.key(),
                    "activity",
                    "badge",
                ]),
            SettingsSearchItem::new(TAB_SETTINGS_SLUG, K::SettingsAnimateTabsTitle.key())
                .with_section(K::SettingsSectionBehavior.key()),
            SettingsSearchItem::new(TAB_SETTINGS_SLUG, K::SettingsCompactPinnedTitle.key())
                .with_section(K::SettingsSectionBehavior.key()),
            SettingsSearchItem::new(TAB_SETTINGS_SLUG, K::SettingsShowSidebarBtnTitle.key())
                .with_section(K::SettingsSectionBehavior.key()),
            SettingsSearchItem::new(TAB_SETTINGS_SLUG, K::SettingsSidebarDefaultTitle.key())
                .with_section(K::SettingsSectionBehavior.key()),
            SettingsSearchItem::new(TAB_SETTINGS_SLUG, K::SettingsSectionWatermark.key())
                .with_keywords([
                    K::SettingsWatermarkOpacity.key(),
                    K::SettingsWatermarkScale.key(),
                    K::SettingsWatermarkColor.key(),
                    K::SettingsWatermarkColorTheme.key(),
                    "watermark",
                ]),
        ]
    }

    fn resolve_session_watermark(
        &self,
        tab_id: TabId,
        session_id: SessionId,
    ) -> Option<SessionWatermark> {
        self.shared.read().resolve_watermark(tab_id, session_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_plugin_api::{PluginHost, PluginsConfig};
    use std::path::PathBuf;

    #[test]
    fn plugin_activates_registers_service_hooks_and_purges_cleanly() {
        let mut host = PluginHost::new();
        let (plugin, ui) = create_plugin();
        assert_eq!(plugin.manifest().capabilities, ui.capabilities());
        assert!(ui.provides_tab_strip());
        host.register(plugin).expect("register succeeds");

        let cfg = PluginsConfig::default();
        host.activate_configured(&cfg, &PathBuf::from("/tmp/pawsh-tabs-test"));
        assert!(host.is_active(&PluginId::from(PLUGIN_ID)));
        assert!(host.hook_mask().is_active(HookFlags::ON_OUTPUT_BURST));
        assert!(host.hook_mask().is_active(HookFlags::ON_TAB_LIFECYCLE));
        assert!(
            host.services()
                .get::<Arc<dyn TabOrganizationProvider>>()
                .is_some()
        );
        let cmd = host
            .commands()
            .get(&CommandId::from(CMD_TOGGLE_SIDEBAR))
            .expect("toggle_sidebar command registered");
        assert_eq!(cmd.keybindings.len(), 1);
        assert_eq!(cmd.keybindings[0].macos, Some("cmd-alt-b"));
        assert_eq!(cmd.keybindings[0].other, Some("alt-shift-b"));
        assert!(host.hook_mask().is_active(HookFlags::ON_TERMINAL_PROGRESS));

        host.deactivate_plugin(&PluginId::from(PLUGIN_ID))
            .expect("deactivate succeeds");
        assert!(!host.hook_mask().is_active(HookFlags::ON_OUTPUT_BURST));
        assert!(
            host.services()
                .get::<Arc<dyn TabOrganizationProvider>>()
                .is_none()
        );
    }

    struct EmptyView;
    impl gpui_kit::Render for EmptyView {
        fn render(
            &mut self,
            _window: &mut Window,
            _cx: &mut gpui_kit::Context<Self>,
        ) -> impl IntoElement {
            div()
        }
    }

    #[gpui_kit::test]
    fn cancelled_drag_watcher_clears_indicator_without_panicking_across_repeated_drags(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        let shared = Arc::new(RwLock::new(TabsState::default()));
        let mut ui = TabsUiPlugin {
            shared: Arc::clone(&shared),
            motion_state: TabMotionState::new(),
            drag_clear_task: None,
            drag_watcher_active: Arc::new(AtomicBool::new(false)),
            last_sink: None,
        };

        let win = cx.open_window(
            gpui_kit::size(gpui_kit::px(400.0), gpui_kit::px(240.0)),
            |_, _| EmptyView,
        );
        let tab1 = TabId::new();
        let tab2 = TabId::new();

        // First cancelled drag outside paint/prepaint must not panic and must clear indicator.
        win.update(cx, |_, window, cx| {
            let _ = ui.handle_message(
                Box::new(TabsMessage::SetDragIndicator(Some(
                    DragDropIndicator::BeforeTab(tab1),
                ))),
                window,
                cx,
            );
        })
        .unwrap();
        assert_eq!(
            shared.read().drag_indicator,
            Some(DragDropIndicator::BeforeTab(tab1))
        );
        assert!(ui.drag_watcher_active.load(Ordering::Acquire));

        cx.background_executor
            .advance_clock(Duration::from_millis(200));
        cx.run_until_parked();
        assert_eq!(shared.read().drag_indicator, None);
        assert!(!ui.drag_watcher_active.load(Ordering::Acquire));

        // Second cancelled drag must spawn a fresh watcher (regression check for one-shot bug).
        win.update(cx, |_, window, cx| {
            let _ = ui.handle_message(
                Box::new(TabsMessage::SetDragIndicator(Some(
                    DragDropIndicator::AfterTab(tab2),
                ))),
                window,
                cx,
            );
        })
        .unwrap();
        assert_eq!(
            shared.read().drag_indicator,
            Some(DragDropIndicator::AfterTab(tab2))
        );
        assert!(ui.drag_watcher_active.load(Ordering::Acquire));

        cx.background_executor
            .advance_clock(Duration::from_millis(200));
        cx.run_until_parked();
        assert_eq!(shared.read().drag_indicator, None);
        assert!(!ui.drag_watcher_active.load(Ordering::Acquire));
    }

    #[test]
    fn tab_organization_provider_delegates_context_menus_grouping_and_dnd() {
        let shared = Arc::new(RwLock::new(TabsState::default()));
        let service = TabsOrganizationService::new(Arc::clone(&shared));
        let ui = TabsUiPlugin {
            shared: Arc::clone(&shared),
            motion_state: TabMotionState::new(),
            drag_clear_task: None,
            drag_watcher_active: Arc::new(AtomicBool::new(false)),
            last_sink: None,
        };

        let t1 = TabId::new();
        let t2 = TabId::new();
        let s1 = SessionId::new();
        let s2 = SessionId::new();
        {
            let mut st = shared.write();
            st.on_tab_opened(t1, s1);
            st.on_tab_opened(t2, s2);
            st.active_tab = Some(t1);
        }

        let dispatch = |actions: Vec<HostAction>| -> Vec<HostAction> {
            let mut out = Vec::new();
            for action in actions {
                if let HostAction::PluginMessage { plugin_id, payload } = action {
                    assert_eq!(plugin_id.as_str(), PLUGIN_ID);
                    let msg = *payload
                        .downcast::<TabsMessage>()
                        .expect("expected TabsMessage payload");
                    out.extend(ui.process_message(msg));
                } else {
                    out.push(action);
                }
            }
            out
        };

        // Right-click tab context menu via provider
        let tab_menu_actions = dispatch(service.open_tab_context_menu(t1, Some(s1), 42.0, 128.0));
        assert!(tab_menu_actions.iter().any(|a| matches!(
            a,
            HostAction::OpenPopover(id) if id.as_str() == OVERLAY_CONTEXT_MENU
        )));
        assert!(matches!(
            shared.read().context_menu,
            Some(ContextMenuState::Tab { tab_id, .. }) if tab_id == t1
        ));

        // Create group for t1 via provider
        let grp_actions = dispatch(service.create_group_for_tab(t1));
        assert!(
            grp_actions
                .iter()
                .any(|a| matches!(a, HostAction::ReorderTabs(_)))
        );
        let snap = service.snapshot();
        assert_eq!(snap.groups.len(), 1);
        let gid = snap.groups[0].id;
        assert_eq!(snap.groups[0].tab_ids, vec![t1]);

        // Right-click group context menu via provider
        let grp_menu_actions = dispatch(service.open_group_context_menu(gid, 48.0, 96.0));
        assert!(grp_menu_actions.iter().any(|a| matches!(
            a,
            HostAction::OpenPopover(id) if id.as_str() == OVERLAY_GROUP_MENU
        )));
        assert!(matches!(
            shared.read().context_menu,
            Some(ContextMenuState::Group { group_id, .. }) if group_id == gid
        ));

        // Drag indicator + drop t2 into group via provider
        let _ = dispatch(service.set_drag_indicator(Some(DragDropIndicator::IntoGroup(gid))));
        assert_eq!(
            service.drag_indicator(),
            Some(DragDropIndicator::IntoGroup(gid))
        );

        let win_id = pawsh_core::WindowId::new();
        let drop_actions = dispatch(service.drop_on_group(
            TabDragPayload::Tab {
                source_window_id: win_id,
                tab_id: t2,
                title: "Tab 2".to_string(),
                color: None,
                pinned: false,
            },
            win_id,
            gid,
            false,
        ));
        assert!(
            drop_actions
                .iter()
                .any(|a| matches!(a, HostAction::ReorderTabs(_)))
        );
        assert_eq!(service.drag_indicator(), None);
        assert_eq!(service.snapshot().groups[0].tab_ids, vec![t1, t2]);

        // Collapse / expand all groups via provider
        let _ = dispatch(service.set_all_groups_collapsed(true));
        assert!(service.snapshot().groups[0].collapsed);
        let _ = dispatch(service.set_all_groups_collapsed(false));
        assert!(!service.snapshot().groups[0].collapsed);

        // Pin tab via provider
        let _ = dispatch(service.toggle_pin_tab(t2));
        assert!(service.is_pinned(t2));
    }

    #[gpui_kit::test]
    fn render_tab_strip_hides_in_left_list_mode_while_syncing_workspace_state(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        let shared = Arc::new(RwLock::new(TabsState::default()));
        let mut ui = TabsUiPlugin {
            shared: Arc::clone(&shared),
            motion_state: TabMotionState::new(),
            drag_clear_task: None,
            drag_watcher_active: Arc::new(AtomicBool::new(false)),
            last_sink: None,
        };

        let win = cx.open_window(
            gpui_kit::size(gpui_kit::px(600.0), gpui_kit::px(400.0)),
            |_, _| EmptyView,
        );
        let t1 = TabId::new();
        let t2 = TabId::new();
        let s1 = SessionId::new();
        let s2 = SessionId::new();
        let tabs = vec![
            pawsh_ui::TabSummary {
                id: t1,
                title: "Shell 1".to_string(),
                transport_id: pawsh_core::LOCAL_TRANSPORT_ID.to_string(),
                icon_path: None,
                color_tag: None,
                connection_state: pawsh_core::ConnectionState::Connected,
                pane_count: 1,
                is_active: true,
                focused_session_id: Some(s1),
                has_custom_title: false,
                is_plugin_view: false,
                running_command: None,
            },
            pawsh_ui::TabSummary {
                id: t2,
                title: "Shell 2".to_string(),
                transport_id: pawsh_core::LOCAL_TRANSPORT_ID.to_string(),
                icon_path: None,
                color_tag: None,
                connection_state: pawsh_core::ConnectionState::Connected,
                pane_count: 1,
                is_active: false,
                focused_session_id: Some(s2),
                has_custom_title: false,
                is_plugin_view: false,
                running_command: None,
            },
        ];

        let theme = pawsh_ui::ResolvedTheme::core_default();
        let i18n = pawsh_core::I18nRegistry::with_core_bundles(pawsh_core::Locale::En).snapshot();
        #[allow(
            clippy::default_trait_access,
            reason = "test constructs default TerminalSettings without importing the concrete config type"
        )]
        let term_settings = Default::default();
        let motion = pawsh_ui::MotionPolicy::instant();
        let commands = pawsh_plugin_api::CommandRegistry::new();
        let services = pawsh_plugin_api::ServiceRegistry::new();
        let sink = pawsh_ui::host_action_sink(|_, _, _| {});

        win.update(cx, |_, window, _| {
            let make_view = |display: pawsh_ui::ActiveSessionsDisplay| WorkspaceRenderView {
                window_id: pawsh_core::WindowId::new(),
                theme: &theme,
                motion: &motion,
                i18n: &i18n,
                system_tone: pawsh_core::ThemeTone::Dark,
                system_accent: None,
                terminal_settings: &term_settings,
                active_sessions_display: display,
                chrome_layout: pawsh_ui::ChromeLayoutState::default(),
                tabs: &tabs,
                active_tab: t1,
                active_pane: None,
                active_session: None,
                active_cursor: None,
                active_env_style: None,
                all_sessions: &[],
                zoomed_pane: None,
                font_zoom_percent: None,
                window_focused: true,
                viewport_size: window.viewport_size(),
                active_overlay: None,
                active_popover: None,
                settings_open: false,
                active_settings_tab: None,
                active_settings_sub_section: None,
                settings_highlight_anchor: None,
                mcp_server_enabled: false,
                reduce_motion: false,
                commands: &commands,
                quick_connect: &[],
                plugin_descriptors: &[],
                services: &services,
            };

            let left_view = make_view(pawsh_ui::ActiveSessionsDisplay::LeftList);
            let mut badges = Vec::new();
            assert!(
                ui.render_tab_strip(&left_view, &mut badges, window, &sink)
                    .is_none(),
                "top tab strip must stay hidden in LeftList mode"
            );
            assert_eq!(
                shared.read().known_tab_order,
                vec![t1, t2],
                "workspace tab order must stay synchronized even when top tab strip is hidden"
            );

            let top_view = make_view(pawsh_ui::ActiveSessionsDisplay::TopTab);
            let mut badges = vec![Vec::new(), Vec::new()];
            assert!(
                ui.render_tab_strip(&top_view, &mut badges, window, &sink)
                    .is_some(),
                "top tab strip must render in TopTab mode"
            );
        })
        .unwrap();
    }

    #[test]
    fn tabs_settings_has_description_and_omits_duplicate_active_sessions_display() {
        let (_domain, ui) = create_plugin();
        let theme = pawsh_ui::ResolvedTheme::core_default();
        let motion = pawsh_ui::MotionPolicy::instant();
        let i18n_reg = pawsh_core::I18nRegistry::with_core_bundles(pawsh_core::Locale::En);
        i18n_reg.register_bundles(&PluginId::from(PLUGIN_ID), i18n::BUNDLES);
        let i18n = i18n_reg.snapshot();
        #[allow(
            clippy::default_trait_access,
            reason = "test constructs default TerminalSettings without importing pawsh_config"
        )]
        let term_settings = Default::default();
        let commands = pawsh_plugin_api::CommandRegistry::new();
        let services = pawsh_plugin_api::ServiceRegistry::new();
        let sink = pawsh_ui::host_action_sink(|_, _, _| {});

        let view = WorkspaceRenderView {
            window_id: pawsh_core::WindowId::new(),
            theme: &theme,
            motion: &motion,
            i18n: &i18n,
            system_tone: pawsh_core::ThemeTone::Dark,
            system_accent: None,
            terminal_settings: &term_settings,
            active_sessions_display: pawsh_ui::ActiveSessionsDisplay::default(),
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
            viewport_size: gpui_kit::size(gpui_kit::px(1024.0), gpui_kit::px(720.0)),
            active_overlay: None,
            active_popover: None,
            settings_open: true,
            active_settings_tab: Some(TAB_SETTINGS_SLUG),
            active_settings_sub_section: None,
            settings_highlight_anchor: None,
            mcp_server_enabled: false,
            reduce_motion: false,
            commands: &commands,
            quick_connect: &[],
            plugin_descriptors: &[],
            services: &services,
        };

        assert!(
            ui.settings_tab_description(TAB_SETTINGS_SLUG, &view)
                .is_some()
        );
        assert_eq!(ui.settings_sub_sections(TAB_SETTINGS_SLUG, &view).len(), 0);
        assert!(
            ui.render_settings_tab(TAB_SETTINGS_SLUG, &view, &sink)
                .is_some()
        );
        let search = ui.settings_search_items(&view);
        assert!(
            !search
                .iter()
                .any(|item| item.title.contains("active_sessions_display")),
            "Active Sessions Display belongs in Core Workspace & Window, not duplicated in pawsh.tabs"
        );
    }
}
