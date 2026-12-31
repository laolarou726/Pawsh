//! Core **Preferences -> Workspace & Window** tab (`P0.6` & `P2.6`).
//!
//! Exposes:
//! - Interface & Chrome (Language, Overall UI Scale, Density, Preferences layout, Titlebar buttons, Panel docks)
//! - Workspace Session Restoration (`restore_workspace`, `restore_window_bounds`, `max_closed_tab_history`)
//! - Starting Window Size & Window Modes (`active_sessions_display`, `window_close_behavior`, `always_on_top`, `minimize_to_tray`)
//! - Quake Drop-Down Visor & Layout Presets
//! - Core fallback `AI & MCP` tab (`render_mcp_server_fallback_tab`) when `pawsh.ai` is inactive

use crate::core_settings::search::{CoreSettingsSearchCallback, SettingsHighlightTarget};
use crate::i18n::AppSettingsKey;
use gpui_kit::{
    AnyElement, Bounds, IntoElement, ParentElement, Pixels, ScrollHandle, SharedString, Styled, div,
};
use pawsh_components::{
    Banner, Button, ButtonVariant, Chip, ControlSize, GroupRowPosition, IconSource, SectionHeader,
    SegmentedControl, SegmentedItem, SegmentedPillStyle, SettingRow, SettingsGroup, Slider,
    TextEditState, TextInput, ToggleRow, Tone,
};
use pawsh_config::{
    ActiveSessionsDisplay, AudioBellMode, QuakeEdge, QuakeLayoutPreset, QuakeMonitor,
    QuakeStatusBarMode, QuakeTabBarMode, SettingsLayoutMode, SidePanelDock, UiDensity,
    WindowCloseBehavior, WindowSettings, WindowStartupSizeMode, WorkspaceSettings,
};
use pawsh_core::{CoreKey, I18nSnapshot, Locale};
use pawsh_motion::MotionPolicy;
use pawsh_plugin_api::{TitlebarButtonDescriptor, TitlebarSlot};
use pawsh_ui::icons::IconName;
use pawsh_ui::{DockableSidePanelDescriptor, I18nUiExt, ResolvedTheme, UiScale, ui_rem};
use rustc_hash::FxHasher;
use std::cell::Cell;
use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};
use std::rc::Rc;

#[inline]
fn titlebar_button_id_hash(id: &str) -> u64 {
    let mut hasher = FxHasher::default();
    id.hash(&mut hasher);
    hasher.finish()
}

/// Canonical slug for Core's built-in `Workspace & Window` preferences tab.
pub const TAB_WORKSPACE: &str = "workspace";

/// Focused in-page sub-category filter for Core's `Workspace & Window` preferences tab.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum WorkspaceSettingsCategory {
    #[default]
    All,
    Interface,
    Window,
    Quake,
}

impl WorkspaceSettingsCategory {
    pub const ALL: [Self; 4] = [Self::All, Self::Interface, Self::Window, Self::Quake];

    pub const SUB_CATEGORIES: [Self; 3] = [Self::Interface, Self::Window, Self::Quake];

    #[inline]
    #[must_use]
    pub const fn slug(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Interface => "interface",
            Self::Window => "window",
            Self::Quake => "quake",
        }
    }

    #[inline]
    #[must_use]
    pub const fn label_key(self) -> AppSettingsKey {
        match self {
            Self::All => AppSettingsKey::WsCatAll,
            Self::Interface => AppSettingsKey::WsCatInterface,
            Self::Window => AppSettingsKey::WsCatWindow,
            Self::Quake => AppSettingsKey::WsCatQuake,
        }
    }

    #[inline]
    #[must_use]
    pub const fn icon(self) -> IconName {
        match self {
            Self::All => IconName::LayoutGrid,
            Self::Interface => IconName::ZoomIn,
            Self::Window => IconName::AppWindow,
            Self::Quake => IconName::PanelTopOpen,
        }
    }

    #[inline]
    #[must_use]
    pub fn for_anchor(anchor: &str) -> Self {
        match anchor {
            "language" | "ui_scale" | "titlebar_buttons" | "panel_positions" => Self::Interface,
            "workspace_restore" | "startup_size" | "window_modes" => Self::Window,
            "quake_visor" | "quake_layout" => Self::Quake,
            _ => Self::All,
        }
    }

    #[inline]
    #[must_use]
    pub fn includes_anchor(self, anchor: &str) -> bool {
        self == Self::All || Self::for_anchor(anchor) == self
    }
}

/// Transient UI input state owned by Core's `Workspace & Window` preferences tab.
#[derive(Clone, Debug)]
pub struct CoreWorkspaceUiState {
    pub width_input: TextEditState,
    pub width_focused: bool,
    pub height_input: TextEditState,
    pub height_focused: bool,
    pub mcp_server_enabled: bool,
}

impl Default for CoreWorkspaceUiState {
    fn default() -> Self {
        Self {
            width_input: TextEditState::new(WindowSettings::DEFAULT_STARTUP_WIDTH.to_string()),
            width_focused: false,
            height_input: TextEditState::new(WindowSettings::DEFAULT_STARTUP_HEIGHT.to_string()),
            height_focused: false,
            mcp_server_enabled: false,
        }
    }
}

impl CoreWorkspaceUiState {
    /// Creates UI state pre-populated from `window_cfg`.
    #[must_use]
    pub fn from_window(window_cfg: &WindowSettings) -> Self {
        let clamped = window_cfg.clamped();
        Self {
            width_input: TextEditState::new(clamped.startup_width.to_string()),
            width_focused: false,
            height_input: TextEditState::new(clamped.startup_height.to_string()),
            height_focused: false,
            mcp_server_enabled: false,
        }
    }

    /// Clears focus and collapses selection on startup dimension text inputs.
    pub fn clear_input_focus(&mut self) -> bool {
        let mut changed = false;
        if self.width_focused {
            self.width_focused = false;
            self.width_input.collapse_selection();
            changed = true;
        }
        if self.height_focused {
            self.height_focused = false;
            self.height_input.collapse_selection();
            changed = true;
        }
        changed
    }

    /// Synchronizes unfocused startup dimension inputs from `window_cfg`.
    pub fn sync_inputs_from_window(&mut self, window_cfg: &WindowSettings) {
        let clamped = window_cfg.clamped();
        if !self.width_focused {
            self.width_input = TextEditState::new(clamped.startup_width.to_string());
        }
        if !self.height_focused {
            self.height_input = TextEditState::new(clamped.startup_height.to_string());
        }
    }

    /// Parses the current width and height input text into clamped `(width, height)` values,
    /// falling back to `fallback` for blank or unparseable fields.
    #[must_use]
    pub fn parse_dimensions(&self, fallback: &WindowSettings) -> (u16, u16) {
        let w = self
            .width_input
            .text()
            .trim()
            .parse::<u16>()
            .map_or(fallback.startup_width, WindowSettings::clamp_width);
        let h = self
            .height_input
            .text()
            .trim()
            .parse::<u16>()
            .map_or(fallback.startup_height, WindowSettings::clamp_height);
        (
            WindowSettings::clamp_width(w),
            WindowSettings::clamp_height(h),
        )
    }
}

const CLOSED_TAB_PRESETS: [usize; 4] = [10, 20, 50, 100];
const SCROLLBACK_PERSIST_PRESETS: [usize; 4] = [1_000, 5_000, 10_000, 50_000];
const QUAKE_HEIGHT_PRESETS: [u8; 4] = [30, 40, 50, 65];
const QUAKE_WIDTH_PRESETS: [u8; 4] = [60, 75, 90, 100];
const QUAKE_MARGIN_PRESETS: [u8; 4] = [0, 8, 16, 24];

/// Actions emitted by Core's `Workspace & Window` preferences tab.
#[derive(Clone, Debug, PartialEq)]
#[allow(
    clippy::enum_variant_names,
    reason = "all workspace preference actions share the Set* imperative naming convention"
)]
pub enum CoreWorkspaceAction {
    SetLocale(Option<Locale>),
    SetWindowCloseBehavior(WindowCloseBehavior),
    SetUiScale(f32),
    ResetUiScale,
    SetUiDensity(UiDensity),
    SetSettingsLayoutMode(SettingsLayoutMode),
    SetTitlebarButtonVisible {
        button_id: String,
        visible: bool,
    },
    ResetTitlebarButtons,
    SetPluginPanelDock {
        plugin_id: String,
        dock: SidePanelDock,
    },
    TogglePluginPanelDock(String),
    ResetPluginPanelDocks,
    SetRestoreWorkspace(bool),
    SetRestoreWindowBounds(bool),
    SetPersistScrollback(bool),
    SetScrollbackMaxLines(usize),
    SetEncryptScrollback(bool),
    SetMaxClosedTabHistory(usize),
    SetStartupSizeMode(WindowStartupSizeMode),
    SetStartupSize {
        width: u16,
        height: u16,
    },
    UseCurrentWindowSize,
    ApplyStartupSizeNow,
    ResetStartupSize,
    SetStartupWidthInputFocus(bool),
    SetStartupWidthInputSelection {
        anchor: Option<usize>,
        cursor: usize,
    },
    ClearStartupWidthInput,
    SetStartupHeightInputFocus(bool),
    SetStartupHeightInputSelection {
        anchor: Option<usize>,
        cursor: usize,
    },
    ClearStartupHeightInput,
    SetActiveSessionsDisplay(ActiveSessionsDisplay),
    SetAlwaysOnTop(bool),
    SetMinimizeToTray(bool),
    SetQuakeEnabled(bool),
    SetQuakeEdge(QuakeEdge),
    SetQuakeHeightPercent(u8),
    SetQuakeWidthPercent(u8),
    SetQuakeEdgeMarginPx(u8),
    SetQuakeMonitor(QuakeMonitor),
    SetQuakeHideOnBlur(bool),
    SetQuakeHideDockIcon(bool),
    ApplyQuakeLayoutPreset(QuakeLayoutPreset),
    SetQuakeSwapBars(bool),
    SetQuakeCompactBars(bool),
    SetQuakeTabBarMode(QuakeTabBarMode),
    SetQuakeStatusBarMode(QuakeStatusBarMode),
    SetQuakeHideWindowControls(bool),
    SetQuakeHideToolbarActions(bool),
    SetQuakeHideSidebars(bool),
    SetQuakeHideAccessoryBars(bool),
    SetMcpServerEnabled(bool),
}

pub type CoreWorkspaceCallback =
    Rc<dyn Fn(CoreWorkspaceAction, &mut gpui_kit::Window, &mut gpui_kit::App)>;

fn nearest_idx_usize(presets: &[usize], val: usize) -> usize {
    presets
        .iter()
        .enumerate()
        .min_by_key(|(_, p)| p.abs_diff(val))
        .map_or(1, |(i, _)| i)
}

fn nearest_idx_u8(presets: &[u8], val: u8) -> usize {
    presets
        .iter()
        .enumerate()
        .min_by_key(|(_, p)| p.abs_diff(val))
        .map_or(1, |(i, _)| i)
}

/// Renders Core's built-in **Preferences -> Workspace & Window** tab.
#[allow(
    clippy::too_many_arguments,
    reason = "GPUI workspace settings tab threads independent config slices, UI state, theme, and callback"
)]
pub fn render_workspace_tab(
    workspace_ui: &CoreWorkspaceUiState,
    workspace: &WorkspaceSettings,
    window_cfg: &WindowSettings,
    current_window_size: (u16, u16),
    active_sessions_display: ActiveSessionsDisplay,
    ui_scale: f32,
    ui_density: UiDensity,
    titlebar_buttons: &[TitlebarButtonDescriptor],
    hidden_titlebar_buttons: &[String],
    _audio_bell: &AudioBellMode,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreWorkspaceCallback,
) -> AnyElement {
    let empty_docks = BTreeMap::new();
    render_workspace_tab_with_highlight(
        workspace_ui,
        workspace,
        window_cfg,
        current_window_size,
        None,
        WindowCloseBehavior::default(),
        active_sessions_display,
        ui_scale,
        ui_density,
        SettingsLayoutMode::default(),
        titlebar_buttons,
        hidden_titlebar_buttons,
        &[],
        &empty_docks,
        i18n,
        theme,
        motion,
        on_action,
        WorkspaceSettingsCategory::All,
        None,
        None,
        None,
        None,
        None,
    )
}

/// Input bundle for [`render_workspace_tab_with_docks`].
pub struct WorkspaceTabDockRenderProps<'a> {
    pub workspace_ui: &'a CoreWorkspaceUiState,
    pub workspace: &'a WorkspaceSettings,
    pub window_cfg: &'a WindowSettings,
    pub current_window_size: (u16, u16),
    pub active_sessions_display: ActiveSessionsDisplay,
    pub ui_scale: f32,
    pub ui_density: UiDensity,
    pub titlebar_buttons: &'a [TitlebarButtonDescriptor],
    pub hidden_titlebar_buttons: &'a [String],
    pub dockable_panels: &'a [DockableSidePanelDescriptor],
    pub plugin_panel_docks: &'a BTreeMap<String, SidePanelDock>,
    pub audio_bell: &'a AudioBellMode,
    pub i18n: &'a I18nSnapshot,
    pub theme: &'a ResolvedTheme,
    pub motion: &'a MotionPolicy,
    pub on_action: &'a CoreWorkspaceCallback,
}

/// Renders Core's **Preferences -> Workspace & Window** tab including active dockable side-panel
/// position controls (`Left` / `Right`).
pub fn render_workspace_tab_with_docks(props: &WorkspaceTabDockRenderProps<'_>) -> AnyElement {
    let _ = props.audio_bell;
    render_workspace_tab_with_highlight(
        props.workspace_ui,
        props.workspace,
        props.window_cfg,
        props.current_window_size,
        None,
        WindowCloseBehavior::default(),
        props.active_sessions_display,
        props.ui_scale,
        props.ui_density,
        SettingsLayoutMode::default(),
        props.titlebar_buttons,
        props.hidden_titlebar_buttons,
        props.dockable_panels,
        props.plugin_panel_docks,
        props.i18n,
        props.theme,
        props.motion,
        props.on_action,
        WorkspaceSettingsCategory::All,
        None,
        None,
        None,
        None,
        None,
    )
}

/// Variant of [`render_workspace_tab`] supporting category filtering, search highlight & prepaint scroll.
#[allow(
    clippy::too_many_arguments,
    reason = "GPUI workspace settings tab threads independent config slices, UI state, theme, callback, category, and search highlight state"
)]
pub(crate) fn render_workspace_tab_with_highlight(
    workspace_ui: &CoreWorkspaceUiState,
    workspace: &WorkspaceSettings,
    window_cfg: &WindowSettings,
    current_window_size: (u16, u16),
    locale: Option<Locale>,
    window_close_behavior: WindowCloseBehavior,
    active_sessions_display: ActiveSessionsDisplay,
    ui_scale: f32,
    ui_density: UiDensity,
    settings_layout_mode: SettingsLayoutMode,
    titlebar_buttons: &[TitlebarButtonDescriptor],
    hidden_titlebar_buttons: &[String],
    dockable_panels: &[DockableSidePanelDescriptor],
    plugin_panel_docks: &BTreeMap<String, SidePanelDock>,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreWorkspaceCallback,
    category: WorkspaceSettingsCategory,
    highlight_target: Option<&SettingsHighlightTarget>,
    content_scroll: Option<&ScrollHandle>,
    viewport_bounds: Option<&Rc<Cell<Option<Bounds<Pixels>>>>>,
    pending_anchor_scroll: Option<&Rc<Cell<bool>>>,
    on_search_action: Option<&CoreSettingsSearchCallback>,
) -> AnyElement {
    let ct = &theme.components;
    let effective_category = match highlight_target {
        Some(h) if !category.includes_anchor(&h.anchor_id) => {
            WorkspaceSettingsCategory::for_anchor(&h.anchor_id)
        }
        _ => category,
    };
    let show = |anchor: &str| effective_category.includes_anchor(anchor);
    let wrap = |anchor: &'static str, el: AnyElement| {
        crate::core_settings::search::wrap_highlighted_section(
            anchor,
            highlight_target,
            content_scroll,
            viewport_bounds,
            pending_anchor_scroll,
            i18n,
            theme,
            motion,
            on_search_action,
            el,
        )
    };

    // 0. Overall UI Scaling section
    let resolved_scale = UiScale::new(ui_scale);
    let resolved_ui_scale = resolved_scale.factor();
    let ui_scale_pct = resolved_scale.percent();
    let scale_span = UiScale::MAX - UiScale::MIN;
    let normalized_scale = ((resolved_ui_scale - UiScale::MIN) / scale_span).clamp(0.0, 1.0);
    let ui_scale_slider_cb = Rc::clone(on_action);
    let ui_scale_reset_cb = Rc::clone(on_action);
    let is_default_scale = (resolved_ui_scale - UiScale::DEFAULT).abs() < 0.005;
    let ui_scale_slider = div().w(ui_rem(160.0)).flex_shrink_0().child(
        Slider::new(
            "ws-ui-scale-slider",
            normalized_scale,
            ct,
            Rc::new(move |t, window, cx| {
                let raw = UiScale::MIN + t.clamp(0.0, 1.0) * scale_span;
                let snapped = (raw / UiScale::STEP).round() * UiScale::STEP;
                ui_scale_slider_cb(
                    CoreWorkspaceAction::SetUiScale(UiScale::new(snapped).factor()),
                    window,
                    cx,
                );
            }),
        )
        .motion(*motion),
    );
    let ui_scale_presets = div()
        .w_full()
        .flex()
        .flex_row()
        .flex_wrap()
        .gap(ui_rem(6.0))
        .children(
            UiScale::PRESETS
                .into_iter()
                .enumerate()
                .map(|(idx, preset)| {
                    let cb = Rc::clone(on_action);
                    let pct = UiScale::new(preset).percent();
                    let active = (resolved_ui_scale - preset).abs() < 0.005;
                    Chip::new(("ws-ui-scale-preset", idx), format!("{pct}%"), ct)
                        .size(ControlSize::Xs)
                        .bordered(true)
                        .active(active)
                        .motion(*motion)
                        .on_click(move |window, cx| {
                            cb(CoreWorkspaceAction::SetUiScale(preset), window, cx);
                        })
                }),
        );
    let mut ui_scale_controls = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(ui_rem(8.0))
        .child(ui_scale_slider)
        .child(
            div()
                .min_w(ui_rem(38.0))
                .text_size(ui_rem(11.5))
                .text_color(ct.text)
                .whitespace_nowrap()
                .child(format!("{ui_scale_pct}%")),
        );
    if !is_default_scale {
        ui_scale_controls = ui_scale_controls.child(
            Button::new(
                "ws-ui-scale-reset-btn",
                i18n.msg_shared(AppSettingsKey::WorkspaceUiScaleReset),
                ct,
            )
            .variant(ButtonVariant::Subtle)
            .size(ControlSize::Xs)
            .motion(*motion)
            .on_click(move |window, cx| {
                ui_scale_reset_cb(CoreWorkspaceAction::ResetUiScale, window, cx);
            }),
        );
    }
    let ui_density_cb = Rc::clone(on_action);
    let ui_density_seg = SegmentedControl::new(
        "ws-ui-density-seg",
        vec![
            SegmentedItem::new(i18n.msg_shared(AppSettingsKey::WorkspaceUiDensityComfortable)),
            SegmentedItem::new(i18n.msg_shared(AppSettingsKey::WorkspaceUiDensityCompact)),
        ],
        usize::from(ui_density.is_compact()),
        ct,
    )
    .size(ControlSize::Sm)
    .compact()
    .pill_style(SegmentedPillStyle::Elevated)
    .motion(*motion)
    .on_change(move |idx, window, cx| {
        let next = if idx == 1 {
            UiDensity::Compact
        } else {
            UiDensity::Comfortable
        };
        ui_density_cb(CoreWorkspaceAction::SetUiDensity(next), window, cx);
    });
    let ui_density_row = SettingRow::new(
        "ws-ui-density-row",
        i18n.msg_shared(AppSettingsKey::WorkspaceUiDensityTitle),
        ct,
    )
    .subtitle(i18n.msg_shared(AppSettingsKey::WorkspaceUiDensityDesc))
    .control(ui_density_seg)
    .motion(*motion);
    let settings_layout_cb = Rc::clone(on_action);
    let settings_layout_seg = SegmentedControl::new(
        "ws-settings-layout-seg",
        vec![
            SegmentedItem::new(i18n.msg_shared(AppSettingsKey::PrefsLayoutModeFlat))
                .icon(IconName::Layers),
            SegmentedItem::new(i18n.msg_shared(AppSettingsKey::PrefsLayoutModeSubMenu))
                .icon(IconName::ListTree),
        ],
        settings_layout_mode.to_index(),
        ct,
    )
    .size(ControlSize::Sm)
    .compact()
    .pill_style(SegmentedPillStyle::Elevated)
    .motion(*motion)
    .on_change(move |idx, window, cx| {
        settings_layout_cb(
            CoreWorkspaceAction::SetSettingsLayoutMode(SettingsLayoutMode::from_index(idx)),
            window,
            cx,
        );
    });
    let settings_layout_row = SettingRow::new(
        "ws-settings-layout-row",
        i18n.msg_shared(AppSettingsKey::WorkspaceSettingsLayoutTitle),
        ct,
    )
    .subtitle(i18n.msg_shared(AppSettingsKey::WorkspaceSettingsLayoutDesc))
    .control(settings_layout_seg)
    .motion(*motion);
    let ui_scale_group = SettingsGroup::new(ct)
        .motion(*motion)
        .child(
            SettingRow::new(
                "ws-ui-scale-row",
                i18n.msg_shared(AppSettingsKey::WorkspaceUiScaleTitle),
                ct,
            )
            .subtitle(i18n.msg_shared(AppSettingsKey::WorkspaceUiScaleDesc))
            .stacked(true)
            .control(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(ui_rem(8.0))
                    .child(ui_scale_controls)
                    .child(ui_scale_presets),
            )
            .motion(*motion),
        )
        .child(ui_density_row)
        .child(settings_layout_row);

    // 0.5 Titlebar Buttons visibility section
    let left_tb_buttons: Vec<&TitlebarButtonDescriptor> = titlebar_buttons
        .iter()
        .filter(|b| b.slot == TitlebarSlot::Left)
        .collect();
    let right_tb_buttons: Vec<&TitlebarButtonDescriptor> = titlebar_buttons
        .iter()
        .filter(|b| b.slot == TitlebarSlot::Right)
        .collect();
    let render_tb_chips = |buttons: &[&TitlebarButtonDescriptor]| {
        div()
            .w_full()
            .flex()
            .flex_row()
            .flex_wrap()
            .gap(ui_rem(6.0))
            .children(buttons.iter().map(|desc| {
                let is_hidden = hidden_titlebar_buttons.iter().any(|h| h == &desc.id);
                let visible = !is_hidden;
                let cb = Rc::clone(on_action);
                let button_id = desc.id.clone();
                let label = i18n.resolve_titlebar_button_label(desc);
                let tip = if visible {
                    i18n.msg_shared(AppSettingsKey::WorkspaceTitlebarButtonHideTip)
                } else {
                    i18n.msg_shared(AppSettingsKey::WorkspaceTitlebarButtonShowTip)
                };
                let mut chip =
                    Chip::new(("ws-tb-btn", titlebar_button_id_hash(&desc.id)), label, ct)
                        .size(ControlSize::Sm)
                        .bordered(true)
                        .active(visible)
                        .tooltip(tip)
                        .motion(*motion)
                        .on_click(move |window, cx| {
                            cb(
                                CoreWorkspaceAction::SetTitlebarButtonVisible {
                                    button_id: button_id.clone(),
                                    visible: !visible,
                                },
                                window,
                                cx,
                            );
                        });
                if let Some(ref icon_path) = desc.icon_path {
                    chip = chip.icon(IconSource::from(icon_path.clone()));
                }
                chip
            }))
    };
    let mut tb_group = SettingsGroup::new(ct).motion(*motion);
    let has_left_tb = !left_tb_buttons.is_empty();
    if has_left_tb {
        tb_group = tb_group.child(
            SettingRow::new(
                "ws-titlebar-buttons-left-row",
                i18n.msg_shared(AppSettingsKey::WorkspaceTitlebarButtonsLeftTitle),
                ct,
            )
            .subtitle(i18n.msg_shared(AppSettingsKey::WorkspaceTitlebarButtonsDesc))
            .stacked(true)
            .control(render_tb_chips(&left_tb_buttons))
            .motion(*motion),
        );
    }
    let mut right_tb_row = SettingRow::new(
        "ws-titlebar-buttons-right-row",
        i18n.msg_shared(AppSettingsKey::WorkspaceTitlebarButtonsRightTitle),
        ct,
    )
    .stacked(true)
    .control(render_tb_chips(&right_tb_buttons))
    .motion(*motion);
    if !has_left_tb {
        right_tb_row =
            right_tb_row.subtitle(i18n.msg_shared(AppSettingsKey::WorkspaceTitlebarButtonsDesc));
    }
    tb_group = tb_group.child(right_tb_row);

    let mut tb_header = SectionHeader::new(
        i18n.msg_shared(AppSettingsKey::WorkspaceSectionTitlebarButtons),
        ct,
    )
    .icon(IconName::PanelTop);
    if !hidden_titlebar_buttons.is_empty() {
        let reset_tb_cb = Rc::clone(on_action);
        tb_header = tb_header.trailing_element(
            Button::new(
                "ws-titlebar-buttons-show-all",
                i18n.msg_shared(AppSettingsKey::WorkspaceTitlebarButtonsShowAll),
                ct,
            )
            .variant(ButtonVariant::Subtle)
            .size(ControlSize::Xs)
            .motion(*motion)
            .on_click(move |window, cx| {
                reset_tb_cb(CoreWorkspaceAction::ResetTitlebarButtons, window, cx);
            }),
        );
    }

    // 1. Workspace Restoration section
    let restore_ws = workspace.restore_workspace;
    let restore_bounds = workspace.restore_window_bounds;
    let restore_cb = Rc::clone(on_action);
    let bounds_cb = Rc::clone(on_action);
    let hist_cb = Rc::clone(on_action);

    let hist_items: Vec<SegmentedItem> = CLOSED_TAB_PRESETS
        .iter()
        .map(|n| SegmentedItem::new(n.to_string()))
        .collect();
    let hist_seg = SegmentedControl::new(
        "ws-closed-history-seg",
        hist_items,
        nearest_idx_usize(&CLOSED_TAB_PRESETS, workspace.max_closed_tab_history),
        ct,
    )
    .size(ControlSize::Xs)
    .compact()
    .pill_style(SegmentedPillStyle::Elevated)
    .motion(*motion)
    .on_change(move |idx, window, cx| {
        if let Some(&cap) = CLOSED_TAB_PRESETS.get(idx) {
            hist_cb(CoreWorkspaceAction::SetMaxClosedTabHistory(cap), window, cx);
        }
    });

    // 1.5 Starting Window Size section
    let startup_mode_cb = Rc::clone(on_action);
    let startup_mode_seg = SegmentedControl::new(
        "ws-startup-size-mode-seg",
        vec![
            SegmentedItem::new(i18n.msg_shared(AppSettingsKey::WorkspaceStartupSizeModeRemember)),
            SegmentedItem::new(i18n.msg_shared(AppSettingsKey::WorkspaceStartupSizeModeCustom)),
            SegmentedItem::new(i18n.msg_shared(AppSettingsKey::WorkspaceStartupSizeModeMaximized)),
        ],
        window_cfg.startup_size_mode.to_index(),
        ct,
    )
    .size(ControlSize::Sm)
    .pill_style(SegmentedPillStyle::Elevated)
    .motion(*motion)
    .on_change(move |idx, window, cx| {
        startup_mode_cb(
            CoreWorkspaceAction::SetStartupSizeMode(WindowStartupSizeMode::from_index(idx)),
            window,
            cx,
        );
    });

    let startup_mode_subtitle = match window_cfg.startup_size_mode {
        WindowStartupSizeMode::RememberLast => {
            if let (Some(rw), Some(rh)) =
                (window_cfg.remembered_width, window_cfg.remembered_height)
            {
                if window_cfg.remembered_maximized {
                    i18n.fmt_shared(AppSettingsKey::workspace_startup_size_memorized_max(rw, rh))
                } else {
                    i18n.fmt_shared(AppSettingsKey::workspace_startup_size_memorized(rw, rh))
                }
            } else {
                i18n.msg_shared(AppSettingsKey::WorkspaceStartupSizeNotMemorized)
            }
        }
        WindowStartupSizeMode::Custom | WindowStartupSizeMode::Maximized => {
            let (cw, ch) = current_window_size;
            i18n.fmt_shared(AppSettingsKey::workspace_startup_size_current(cw, ch))
        }
    };

    let width_display = if workspace_ui.width_focused || !workspace_ui.width_input.is_empty() {
        workspace_ui.width_input.clone()
    } else {
        TextEditState::new(window_cfg.startup_width.to_string())
    };
    let height_display = if workspace_ui.height_focused || !workspace_ui.height_input.is_empty() {
        workspace_ui.height_input.clone()
    } else {
        TextEditState::new(window_cfg.startup_height.to_string())
    };
    let (pending_w, pending_h) = workspace_ui.parse_dimensions(window_cfg);

    let width_focus_cb = Rc::clone(on_action);
    let width_sel_cb = Rc::clone(on_action);
    let width_clear_cb = Rc::clone(on_action);
    let width_input = TextInput::from_state("ws-startup-width-input", &width_display, ct)
        .placeholder(i18n.msg_shared(AppSettingsKey::WorkspaceStartupSizeWidthPlaceholder))
        .focused(workspace_ui.width_focused)
        .size(ControlSize::Sm)
        .clear_icon(IconName::Close)
        .clear_tooltip(i18n.msg_shared(AppSettingsKey::TooltipClear))
        .motion(*motion)
        .on_focus(move |window, cx| {
            width_focus_cb(
                CoreWorkspaceAction::SetStartupWidthInputFocus(true),
                window,
                cx,
            );
        })
        .on_selection_change(move |anchor, cursor, window, cx| {
            width_sel_cb(
                CoreWorkspaceAction::SetStartupWidthInputSelection { anchor, cursor },
                window,
                cx,
            );
        })
        .on_clear(move |window, cx| {
            width_clear_cb(CoreWorkspaceAction::ClearStartupWidthInput, window, cx);
        });

    let height_focus_cb = Rc::clone(on_action);
    let height_sel_cb = Rc::clone(on_action);
    let height_clear_cb = Rc::clone(on_action);
    let height_input = TextInput::from_state("ws-startup-height-input", &height_display, ct)
        .placeholder(i18n.msg_shared(AppSettingsKey::WorkspaceStartupSizeHeightPlaceholder))
        .focused(workspace_ui.height_focused)
        .size(ControlSize::Sm)
        .clear_icon(IconName::Close)
        .clear_tooltip(i18n.msg_shared(AppSettingsKey::TooltipClear))
        .motion(*motion)
        .on_focus(move |window, cx| {
            height_focus_cb(
                CoreWorkspaceAction::SetStartupHeightInputFocus(true),
                window,
                cx,
            );
        })
        .on_selection_change(move |anchor, cursor, window, cx| {
            height_sel_cb(
                CoreWorkspaceAction::SetStartupHeightInputSelection { anchor, cursor },
                window,
                cx,
            );
        })
        .on_clear(move |window, cx| {
            height_clear_cb(CoreWorkspaceAction::ClearStartupHeightInput, window, cx);
        });

    let apply_dims_cb = Rc::clone(on_action);
    let apply_dims_btn = Button::new(
        "ws-startup-dims-apply-btn",
        i18n.msg_shared(AppSettingsKey::ActionApply),
        ct,
    )
    .variant(ButtonVariant::Subtle)
    .size(ControlSize::Sm)
    .motion(*motion)
    .on_click(move |window, cx| {
        apply_dims_cb(
            CoreWorkspaceAction::SetStartupSize {
                width: pending_w,
                height: pending_h,
            },
            window,
            cx,
        );
    });

    let (eff_w, eff_h, _) = window_cfg.resolved_startup_size();
    let size_preset_chips = div()
        .w_full()
        .flex()
        .flex_row()
        .flex_wrap()
        .gap(ui_rem(6.0))
        .children(
            WindowSettings::STARTUP_SIZE_PRESETS
                .into_iter()
                .enumerate()
                .map(|(idx, (pw, ph))| {
                    let cb = Rc::clone(on_action);
                    let active = eff_w == pw && eff_h == ph;
                    Chip::new(("ws-startup-size-preset", idx), format!("{pw}×{ph}"), ct)
                        .size(ControlSize::Xs)
                        .bordered(true)
                        .active(active)
                        .motion(*motion)
                        .on_click(move |window, cx| {
                            cb(
                                CoreWorkspaceAction::SetStartupSize {
                                    width: pw,
                                    height: ph,
                                },
                                window,
                                cx,
                            );
                        })
                }),
        );

    let use_cur_cb = Rc::clone(on_action);
    let apply_now_cb = Rc::clone(on_action);
    let reset_size_cb = Rc::clone(on_action);
    let size_action_btns = div()
        .w_full()
        .flex()
        .flex_row()
        .flex_wrap()
        .gap(ui_rem(6.0))
        .child(
            Button::new(
                "ws-startup-use-current-btn",
                i18n.msg_shared(AppSettingsKey::WorkspaceStartupSizeUseCurrent),
                ct,
            )
            .variant(ButtonVariant::Subtle)
            .size(ControlSize::Xs)
            .motion(*motion)
            .on_click(move |window, cx| {
                use_cur_cb(CoreWorkspaceAction::UseCurrentWindowSize, window, cx);
            }),
        )
        .child(
            Button::new(
                "ws-startup-apply-now-btn",
                i18n.msg_shared(AppSettingsKey::WorkspaceStartupSizeApplyNow),
                ct,
            )
            .variant(ButtonVariant::Subtle)
            .size(ControlSize::Xs)
            .motion(*motion)
            .on_click(move |window, cx| {
                apply_now_cb(CoreWorkspaceAction::ApplyStartupSizeNow, window, cx);
            }),
        )
        .child(
            Button::new(
                "ws-startup-reset-btn",
                i18n.msg_shared(AppSettingsKey::WorkspaceStartupSizeReset),
                ct,
            )
            .variant(ButtonVariant::Subtle)
            .size(ControlSize::Xs)
            .motion(*motion)
            .on_click(move |window, cx| {
                reset_size_cb(CoreWorkspaceAction::ResetStartupSize, window, cx);
            }),
        );

    let dimensions_control = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(8.0))
        .child(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(ui_rem(6.0))
                .child(div().flex_1().min_w(ui_rem(64.0)).child(width_input))
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(ui_rem(12.0))
                        .text_color(theme.text_muted)
                        .child("×"),
                )
                .child(div().flex_1().min_w(ui_rem(64.0)).child(height_input))
                .child(div().flex_shrink_0().child(apply_dims_btn)),
        )
        .child(size_preset_chips)
        .child(size_action_btns);

    let startup_size_group = SettingsGroup::new(ct)
        .motion(*motion)
        .child(
            SettingRow::new(
                "ws-startup-size-mode-row",
                i18n.msg_shared(AppSettingsKey::WorkspaceStartupSizeModeLabel),
                ct,
            )
            .subtitle(startup_mode_subtitle)
            .stacked(true)
            .control(startup_mode_seg)
            .motion(*motion),
        )
        .child(
            SettingRow::new(
                "ws-startup-size-dims-row",
                i18n.msg_shared(AppSettingsKey::WorkspaceStartupSizeDimensionsLabel),
                ct,
            )
            .stacked(true)
            .control(dimensions_control)
            .motion(*motion),
        );

    // 2. Window Modes & Active Sessions Display section
    let always_on_top = window_cfg.always_on_top;
    let minimize_to_tray = window_cfg.minimize_to_tray;
    let sessions_disp_cb = Rc::clone(on_action);
    let close_behavior_cb = Rc::clone(on_action);
    let top_cb = Rc::clone(on_action);
    let tray_cb = Rc::clone(on_action);

    let close_choices = [
        WindowCloseBehavior::ConfirmWhenActive,
        WindowCloseBehavior::ExitImmediately,
    ];
    let close_idx = close_choices
        .iter()
        .position(|&b| b == window_close_behavior)
        .unwrap_or(0);
    let close_behavior_seg = SegmentedControl::new(
        "ws-window-close-segmented",
        vec![
            SegmentedItem::new(i18n.msg_shared(AppSettingsKey::WindowCloseBehaviorConfirm)),
            SegmentedItem::new(i18n.msg_shared(AppSettingsKey::WindowCloseBehaviorExitNow)),
        ],
        close_idx,
        ct,
    )
    .size(ControlSize::Sm)
    .pill_style(SegmentedPillStyle::Elevated)
    .motion(*motion)
    .on_change(move |idx, window, cx| {
        if let Some(&choice) = close_choices.get(idx) {
            close_behavior_cb(
                CoreWorkspaceAction::SetWindowCloseBehavior(choice),
                window,
                cx,
            );
        }
    });

    let sessions_disp_seg = SegmentedControl::new(
        "ws-active-sessions-display-seg",
        vec![
            SegmentedItem::new(i18n.msg_shared(AppSettingsKey::WorkspaceActiveSessionsTopTab)),
            SegmentedItem::new(i18n.msg_shared(AppSettingsKey::WorkspaceActiveSessionsLeftList)),
            SegmentedItem::new(i18n.msg_shared(AppSettingsKey::WorkspaceActiveSessionsBoth)),
        ],
        active_sessions_display.to_index(),
        ct,
    )
    .size(ControlSize::Sm)
    .pill_style(SegmentedPillStyle::Elevated)
    .motion(*motion)
    .on_change(move |idx, window, cx| {
        sessions_disp_cb(
            CoreWorkspaceAction::SetActiveSessionsDisplay(ActiveSessionsDisplay::from_index(idx)),
            window,
            cx,
        );
    });

    // 3. Quake Visor section
    let quake = &window_cfg.quake;
    let quake_enabled = quake.enabled;
    let quake_hide_on_blur = quake.hide_on_blur;
    let quake_en_cb = Rc::clone(on_action);
    let quake_blur_cb = Rc::clone(on_action);
    let quake_edge_cb = Rc::clone(on_action);
    let quake_height_cb = Rc::clone(on_action);

    let edge_idx = match quake.edge {
        QuakeEdge::Top => 0,
        QuakeEdge::Bottom => 1,
        QuakeEdge::Left => 2,
        QuakeEdge::Right => 3,
    };
    let edge_seg = SegmentedControl::new(
        "ws-quake-edge-seg",
        vec![
            SegmentedItem::new(i18n.msg_shared(AppSettingsKey::WorkspaceQuakeEdgeTop)),
            SegmentedItem::new(i18n.msg_shared(AppSettingsKey::WorkspaceQuakeEdgeBottom)),
            SegmentedItem::new(i18n.msg_shared(AppSettingsKey::WorkspaceQuakeEdgeLeft)),
            SegmentedItem::new(i18n.msg_shared(AppSettingsKey::WorkspaceQuakeEdgeRight)),
        ],
        edge_idx,
        ct,
    )
    .size(ControlSize::Xs)
    .compact()
    .pill_style(SegmentedPillStyle::Elevated)
    .disabled(!quake.enabled)
    .motion(*motion)
    .on_change(move |idx, window, cx| {
        let edge = match idx {
            1 => QuakeEdge::Bottom,
            2 => QuakeEdge::Left,
            3 => QuakeEdge::Right,
            _ => QuakeEdge::Top,
        };
        quake_edge_cb(CoreWorkspaceAction::SetQuakeEdge(edge), window, cx);
    });

    let height_items: Vec<SegmentedItem> = QUAKE_HEIGHT_PRESETS
        .iter()
        .map(|pct| SegmentedItem::new(format!("{pct}%")))
        .collect();
    let height_seg = SegmentedControl::new(
        "ws-quake-height-seg",
        height_items,
        nearest_idx_u8(&QUAKE_HEIGHT_PRESETS, quake.height_percent),
        ct,
    )
    .size(ControlSize::Xs)
    .compact()
    .pill_style(SegmentedPillStyle::Elevated)
    .disabled(!quake.enabled)
    .motion(*motion)
    .on_change(move |idx, window, cx| {
        if let Some(&pct) = QUAKE_HEIGHT_PRESETS.get(idx) {
            quake_height_cb(CoreWorkspaceAction::SetQuakeHeightPercent(pct), window, cx);
        }
    });

    let quake_width_cb = Rc::clone(on_action);
    let width_items: Vec<SegmentedItem> = QUAKE_WIDTH_PRESETS
        .iter()
        .map(|pct| SegmentedItem::new(format!("{pct}%")))
        .collect();
    let width_seg = SegmentedControl::new(
        "ws-quake-width-seg",
        width_items,
        nearest_idx_u8(&QUAKE_WIDTH_PRESETS, quake.width_percent),
        ct,
    )
    .size(ControlSize::Xs)
    .compact()
    .pill_style(SegmentedPillStyle::Elevated)
    .disabled(!quake.enabled)
    .motion(*motion)
    .on_change(move |idx, window, cx| {
        if let Some(&pct) = QUAKE_WIDTH_PRESETS.get(idx) {
            quake_width_cb(CoreWorkspaceAction::SetQuakeWidthPercent(pct), window, cx);
        }
    });

    let quake_margin_cb = Rc::clone(on_action);
    let margin_items: Vec<SegmentedItem> = QUAKE_MARGIN_PRESETS
        .iter()
        .map(|m| SegmentedItem::new(m.to_string()))
        .collect();
    let margin_seg = SegmentedControl::new(
        "ws-quake-margin-seg",
        margin_items,
        nearest_idx_u8(&QUAKE_MARGIN_PRESETS, quake.edge_margin_px),
        ct,
    )
    .size(ControlSize::Xs)
    .compact()
    .pill_style(SegmentedPillStyle::Elevated)
    .disabled(!quake.enabled)
    .motion(*motion)
    .on_change(move |idx, window, cx| {
        if let Some(&m) = QUAKE_MARGIN_PRESETS.get(idx) {
            quake_margin_cb(CoreWorkspaceAction::SetQuakeEdgeMarginPx(m), window, cx);
        }
    });

    let quake_monitor_cb = Rc::clone(on_action);
    let custom_monitor = match &quake.monitor {
        QuakeMonitor::Index(_) | QuakeMonitor::Named(_) => Some(quake.monitor.clone()),
        QuakeMonitor::Active | QuakeMonitor::Primary => None,
    };
    let mut monitor_items = vec![
        SegmentedItem::new(i18n.msg_shared(AppSettingsKey::WorkspaceQuakeMonitorActive)),
        SegmentedItem::new(i18n.msg_shared(AppSettingsKey::WorkspaceQuakeMonitorPrimary)),
    ];
    let monitor_idx = match &quake.monitor {
        QuakeMonitor::Active => 0,
        QuakeMonitor::Primary => 1,
        QuakeMonitor::Index(_) | QuakeMonitor::Named(_) => {
            monitor_items.push(SegmentedItem::new(
                i18n.msg_shared(AppSettingsKey::WorkspaceQuakeMonitorCustom),
            ));
            2
        }
    };
    let monitor_seg = SegmentedControl::new("ws-quake-monitor-seg", monitor_items, monitor_idx, ct)
        .size(ControlSize::Xs)
        .compact()
        .pill_style(SegmentedPillStyle::Elevated)
        .disabled(!quake.enabled)
        .motion(*motion)
        .on_change(move |idx, window, cx| {
            let next = match idx {
                1 => QuakeMonitor::Primary,
                2 => custom_monitor.clone().unwrap_or(QuakeMonitor::Active),
                _ => QuakeMonitor::Active,
            };
            quake_monitor_cb(CoreWorkspaceAction::SetQuakeMonitor(next), window, cx);
        });

    // 4. Quake UI Layout section (extracted into helper to keep stack frames lean)
    let quake_layout_group = render_quake_layout_group(quake, i18n, theme, motion, on_action);

    let persist_sb = workspace.persist_scrollback;
    let encrypt_sb = workspace.encrypt_scrollback;
    let persist_sb_cb = Rc::clone(on_action);
    let encrypt_sb_cb = Rc::clone(on_action);
    let sb_lines_cb = Rc::clone(on_action);
    let sb_lines_seg = SegmentedControl::new(
        "ws-scrollback-max-lines-seg",
        vec![
            SegmentedItem::new("1K"),
            SegmentedItem::new("5K"),
            SegmentedItem::new("10K"),
            SegmentedItem::new("50K"),
        ],
        nearest_idx_usize(
            &SCROLLBACK_PERSIST_PRESETS,
            workspace.effective_scrollback_max_lines(),
        ),
        ct,
    )
    .size(ControlSize::Xs)
    .compact()
    .pill_style(SegmentedPillStyle::Elevated)
    .disabled(!workspace.restore_workspace || !persist_sb)
    .motion(*motion)
    .on_change(move |idx, window, cx| {
        let cap = SCROLLBACK_PERSIST_PRESETS
            .get(idx)
            .copied()
            .unwrap_or(WorkspaceSettings::DEFAULT_SCROLLBACK_MAX_LINES);
        sb_lines_cb(CoreWorkspaceAction::SetScrollbackMaxLines(cap), window, cx);
    });

    let mut persist_sb_row = ToggleRow::new(
        "ws-persist-scrollback",
        i18n.msg_shared(AppSettingsKey::WorkspacePersistScrollbackTitle),
        persist_sb,
        ct,
    )
    .indent(true)
    .disabled(!workspace.restore_workspace)
    .group_position(GroupRowPosition::Middle)
    .motion(*motion)
    .on_toggle(move |window, cx| {
        persist_sb_cb(
            CoreWorkspaceAction::SetPersistScrollback(!persist_sb),
            window,
            cx,
        );
    });
    if persist_sb {
        persist_sb_row = persist_sb_row
            .subtitle(i18n.msg_shared(AppSettingsKey::WorkspacePersistScrollbackDesc));
    }

    let mut session_group = SettingsGroup::new(ct)
        .motion(*motion)
        .child(
            ToggleRow::new(
                "ws-restore-workspace",
                i18n.msg_shared(AppSettingsKey::WorkspaceRestoreTitle),
                workspace.restore_workspace,
                ct,
            )
            .group_position(GroupRowPosition::First)
            .motion(*motion)
            .on_toggle(move |window, cx| {
                restore_cb(
                    CoreWorkspaceAction::SetRestoreWorkspace(!restore_ws),
                    window,
                    cx,
                );
            }),
        )
        .child(
            ToggleRow::new(
                "ws-restore-bounds",
                i18n.msg_shared(AppSettingsKey::WorkspaceRestoreBoundsTitle),
                workspace.restore_window_bounds,
                ct,
            )
            .indent(true)
            .disabled(!workspace.restore_workspace)
            .group_position(GroupRowPosition::Middle)
            .motion(*motion)
            .on_toggle(move |window, cx| {
                bounds_cb(
                    CoreWorkspaceAction::SetRestoreWindowBounds(!restore_bounds),
                    window,
                    cx,
                );
            }),
        )
        .child(persist_sb_row);
    if persist_sb {
        session_group = session_group
            .child(
                SettingRow::new(
                    "ws-scrollback-max-lines-row",
                    i18n.msg_shared(AppSettingsKey::WorkspaceScrollbackMaxLinesTitle),
                    ct,
                )
                .indent(true)
                .disabled(!workspace.restore_workspace)
                .control(sb_lines_seg)
                .motion(*motion),
            )
            .child(
                ToggleRow::new(
                    "ws-encrypt-scrollback",
                    i18n.msg_shared(AppSettingsKey::WorkspaceEncryptScrollbackTitle),
                    encrypt_sb,
                    ct,
                )
                .subtitle(i18n.msg_shared(AppSettingsKey::WorkspaceEncryptScrollbackDesc))
                .indent(true)
                .disabled(!workspace.restore_workspace)
                .group_position(GroupRowPosition::Middle)
                .motion(*motion)
                .on_toggle(move |window, cx| {
                    encrypt_sb_cb(
                        CoreWorkspaceAction::SetEncryptScrollback(!encrypt_sb),
                        window,
                        cx,
                    );
                }),
            );
    }
    session_group = session_group.child(
        SettingRow::new(
            "ws-closed-history-row",
            i18n.msg_shared(AppSettingsKey::WorkspaceClosedHistoryTitle),
            ct,
        )
        .control(hist_seg)
        .motion(*motion),
    );

    let window_group = SettingsGroup::new(ct)
        .motion(*motion)
        .child(
            SettingRow::new(
                "ws-active-sessions-display-row",
                i18n.msg_shared(AppSettingsKey::WorkspaceActiveSessionsDisplayTitle),
                ct,
            )
            .stacked(true)
            .control(sessions_disp_seg)
            .motion(*motion),
        )
        .child(
            SettingRow::new(
                "ws-window-close-row",
                i18n.msg_shared(AppSettingsKey::WindowCloseBehaviorLabel),
                ct,
            )
            .stacked(true)
            .control(close_behavior_seg)
            .motion(*motion),
        )
        .child(
            ToggleRow::new(
                "ws-always-on-top",
                i18n.msg_shared(AppSettingsKey::WorkspaceAlwaysOnTopTitle),
                window_cfg.always_on_top,
                ct,
            )
            .group_position(GroupRowPosition::Middle)
            .motion(*motion)
            .on_toggle(move |window, cx| {
                top_cb(
                    CoreWorkspaceAction::SetAlwaysOnTop(!always_on_top),
                    window,
                    cx,
                );
            }),
        )
        .child(
            ToggleRow::new(
                "ws-minimize-to-tray",
                i18n.msg_shared(AppSettingsKey::WorkspaceMinimizeToTrayTitle),
                window_cfg.minimize_to_tray,
                ct,
            )
            .group_position(GroupRowPosition::Last)
            .motion(*motion)
            .on_toggle(move |window, cx| {
                tray_cb(
                    CoreWorkspaceAction::SetMinimizeToTray(!minimize_to_tray),
                    window,
                    cx,
                );
            }),
        );

    let show_quake_details =
        should_show_quake_details(quake.enabled, effective_category, highlight_target);
    let mut quake_group = SettingsGroup::new(ct).motion(*motion).child(
        ToggleRow::new(
            "ws-quake-enabled",
            i18n.msg_shared(AppSettingsKey::WorkspaceQuakeEnabledTitle),
            quake.enabled,
            ct,
        )
        .subtitle(i18n.msg_shared(AppSettingsKey::WorkspaceQuakeEnabledSubtitle))
        .group_position(GroupRowPosition::First)
        .motion(*motion)
        .on_toggle(move |window, cx| {
            quake_en_cb(
                CoreWorkspaceAction::SetQuakeEnabled(!quake_enabled),
                window,
                cx,
            );
        }),
    );
    if show_quake_details {
        quake_group = quake_group
            .child(
                SettingRow::new(
                    "ws-quake-edge-row",
                    i18n.msg_shared(AppSettingsKey::WorkspaceQuakeEdgeLabel),
                    ct,
                )
                .indent(true)
                .disabled(!quake.enabled)
                .control(edge_seg)
                .motion(*motion),
            )
            .child(
                SettingRow::new(
                    "ws-quake-height-row",
                    i18n.msg_shared(AppSettingsKey::WorkspaceQuakeHeightLabel),
                    ct,
                )
                .indent(true)
                .disabled(!quake.enabled)
                .control(height_seg)
                .motion(*motion),
            )
            .child(
                SettingRow::new(
                    "ws-quake-width-row",
                    i18n.msg_shared(AppSettingsKey::WorkspaceQuakeWidthLabel),
                    ct,
                )
                .indent(true)
                .disabled(!quake.enabled)
                .control(width_seg)
                .motion(*motion),
            )
            .child(
                SettingRow::new(
                    "ws-quake-margin-row",
                    i18n.msg_shared(AppSettingsKey::WorkspaceQuakeMarginLabel),
                    ct,
                )
                .indent(true)
                .disabled(!quake.enabled)
                .control(margin_seg)
                .motion(*motion),
            )
            .child(
                SettingRow::new(
                    "ws-quake-monitor-row",
                    i18n.msg_shared(AppSettingsKey::WorkspaceQuakeMonitorLabel),
                    ct,
                )
                .indent(true)
                .disabled(!quake.enabled)
                .control(monitor_seg)
                .motion(*motion),
            )
            .child(
                ToggleRow::new(
                    "ws-quake-hide-blur",
                    i18n.msg_shared(AppSettingsKey::WorkspaceQuakeHideOnBlurTitle),
                    quake.hide_on_blur,
                    ct,
                )
                .indent(true)
                .disabled(!quake.enabled)
                .group_position(if cfg!(target_os = "macos") {
                    GroupRowPosition::Middle
                } else {
                    GroupRowPosition::Last
                })
                .motion(*motion)
                .on_toggle(move |window, cx| {
                    quake_blur_cb(
                        CoreWorkspaceAction::SetQuakeHideOnBlur(!quake_hide_on_blur),
                        window,
                        cx,
                    );
                }),
            );
        #[cfg(target_os = "macos")]
        {
            let quake_hide_dock_icon = quake.hide_dock_icon;
            let quake_dock_cb = Rc::clone(on_action);
            quake_group = quake_group.child(
                ToggleRow::new(
                    "ws-quake-hide-dock-icon",
                    i18n.msg_shared(AppSettingsKey::WorkspaceQuakeHideDockIconTitle),
                    quake.hide_dock_icon,
                    ct,
                )
                .subtitle(i18n.msg_shared(AppSettingsKey::WorkspaceQuakeHideDockIconDesc))
                .indent(true)
                .disabled(!quake.enabled)
                .group_position(GroupRowPosition::Last)
                .motion(*motion)
                .on_toggle(move |window, cx| {
                    quake_dock_cb(
                        CoreWorkspaceAction::SetQuakeHideDockIcon(!quake_hide_dock_icon),
                        window,
                        cx,
                    );
                }),
            );
        }
    } else {
        quake_group = quake_group.child(
            div()
                .w_full()
                .px(ui_rem(ct.metrics.row_pad_x))
                .py(ui_rem(ct.metrics.row_pad_y))
                .text_size(ui_rem(11.0))
                .text_color(ct.text_muted)
                .child(i18n.msg_shared(AppSettingsKey::WsQuakeDisabledHint)),
        );
    }

    let mut col = div().w_full().flex().flex_col().gap(ui_rem(14.0));

    // Category 1: Interface & Chrome
    if show("language") {
        col = col.child(wrap(
            "language",
            render_language_section(locale, i18n, theme, motion, on_action),
        ));
    }
    if show("ui_scale") {
        col = col.child(wrap(
            "ui_scale",
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(ui_rem(6.0))
                .child(
                    SectionHeader::new(
                        i18n.msg_shared(AppSettingsKey::WorkspaceSectionUiScale),
                        ct,
                    )
                    .icon(IconName::ZoomIn),
                )
                .child(ui_scale_group)
                .into_any_element(),
        ));
    }
    if show("titlebar_buttons") {
        col = col.child(wrap(
            "titlebar_buttons",
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(ui_rem(6.0))
                .child(tb_header)
                .child(tb_group)
                .into_any_element(),
        ));
    }
    if show("panel_positions") && !dockable_panels.is_empty() {
        col = col.child(wrap(
            "panel_positions",
            crate::core_settings::panel_positions_section::render_panel_positions_section(
                dockable_panels,
                plugin_panel_docks,
                i18n,
                theme,
                motion,
                on_action,
            ),
        ));
    }

    // Category 2: Window & Sessions
    if show("workspace_restore") {
        col = col.child(wrap(
            "workspace_restore",
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(ui_rem(6.0))
                .child(
                    SectionHeader::new(
                        i18n.msg_shared(AppSettingsKey::WorkspaceSectionSession),
                        ct,
                    )
                    .icon(IconName::PanelTop),
                )
                .child(session_group)
                .into_any_element(),
        ));
    }
    if show("startup_size") {
        col = col.child(wrap(
            "startup_size",
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(ui_rem(6.0))
                .child(
                    SectionHeader::new(
                        i18n.msg_shared(AppSettingsKey::WorkspaceSectionStartupSize),
                        ct,
                    )
                    .icon(IconName::Maximize),
                )
                .child(startup_size_group)
                .into_any_element(),
        ));
    }
    if show("window_modes") {
        col = col.child(wrap(
            "window_modes",
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(ui_rem(6.0))
                .child(
                    SectionHeader::new(i18n.msg_shared(AppSettingsKey::WorkspaceSectionWindow), ct)
                        .icon(IconName::AppWindow),
                )
                .child(window_group)
                .into_any_element(),
        ));
    }

    // Category 3: Quake Visor
    if show("quake_visor") {
        col = col.child(wrap(
            "quake_visor",
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(ui_rem(6.0))
                .child(
                    SectionHeader::new(i18n.msg_shared(AppSettingsKey::WorkspaceSectionQuake), ct)
                        .icon(IconName::PanelTopOpen),
                )
                .child(quake_group)
                .into_any_element(),
        ));
    }
    if show("quake_layout") && show_quake_details {
        col = col.child(wrap(
            "quake_layout",
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(ui_rem(6.0))
                .child(
                    SectionHeader::new(
                        i18n.msg_shared(AppSettingsKey::WorkspaceSectionQuakeLayout),
                        ct,
                    )
                    .icon(IconName::LayoutGrid),
                )
                .child(quake_layout_group)
                .into_any_element(),
        ));
    }

    col.into_any_element()
}

fn render_quake_layout_group(
    quake: &pawsh_config::QuakeSettings,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreWorkspaceCallback,
) -> AnyElement {
    let ct = &theme.components;
    let layout = &quake.layout;
    let active_preset = layout.matching_preset();
    let swap_bars = layout.swap_bars;
    let compact_bars = layout.compact_bars;
    let hide_win_ctrl = layout.hide_window_controls;
    let hide_toolbar = layout.hide_toolbar_actions;
    let hide_sidebars = layout.hide_sidebars;
    let hide_accessory = layout.hide_accessory_bars;

    let swap_cb = Rc::clone(on_action);
    let compact_cb = Rc::clone(on_action);
    let tab_bar_cb = Rc::clone(on_action);
    let status_bar_cb = Rc::clone(on_action);
    let win_ctrl_cb = Rc::clone(on_action);
    let toolbar_cb = Rc::clone(on_action);
    let sidebars_cb = Rc::clone(on_action);
    let accessory_cb = Rc::clone(on_action);

    let preset_chips = div()
        .w_full()
        .flex()
        .flex_row()
        .flex_wrap()
        .gap(ui_rem(6.0))
        .children(QuakeLayoutPreset::ALL.into_iter().map(|preset| {
            let label = match preset {
                QuakeLayoutPreset::Standard => {
                    i18n.msg_shared(AppSettingsKey::WorkspaceQuakePresetStandard)
                }
                QuakeLayoutPreset::BottomTabs => {
                    i18n.msg_shared(AppSettingsKey::WorkspaceQuakePresetBottomTabs)
                }
                QuakeLayoutPreset::Minimal => {
                    i18n.msg_shared(AppSettingsKey::WorkspaceQuakePresetMinimal)
                }
                QuakeLayoutPreset::Zen => i18n.msg_shared(AppSettingsKey::WorkspaceQuakePresetZen),
            };
            let id = match preset {
                QuakeLayoutPreset::Standard => "ws-quake-preset-standard",
                QuakeLayoutPreset::BottomTabs => "ws-quake-preset-bottom-tabs",
                QuakeLayoutPreset::Minimal => "ws-quake-preset-minimal",
                QuakeLayoutPreset::Zen => "ws-quake-preset-zen",
            };
            let cb = Rc::clone(on_action);
            Chip::new(id, label, ct)
                .size(ControlSize::Xs)
                .bordered(true)
                .active(active_preset == Some(preset))
                .disabled(!quake.enabled)
                .motion(*motion)
                .on_click(move |window, cx| {
                    cb(
                        CoreWorkspaceAction::ApplyQuakeLayoutPreset(preset),
                        window,
                        cx,
                    );
                })
        }));

    let tab_bar_seg = SegmentedControl::new(
        "ws-quake-tabbar-seg",
        vec![
            SegmentedItem::new(i18n.msg_shared(AppSettingsKey::WorkspaceQuakeTabBarAlways)),
            SegmentedItem::new(i18n.msg_shared(AppSettingsKey::WorkspaceQuakeTabBarMulti)),
            SegmentedItem::new(i18n.msg_shared(AppSettingsKey::WorkspaceQuakeTabBarHidden)),
        ],
        layout.tab_bar_mode.to_index(),
        ct,
    )
    .size(ControlSize::Xs)
    .compact()
    .pill_style(SegmentedPillStyle::Elevated)
    .disabled(!quake.enabled)
    .motion(*motion)
    .on_change(move |idx, window, cx| {
        tab_bar_cb(
            CoreWorkspaceAction::SetQuakeTabBarMode(QuakeTabBarMode::from_index(idx)),
            window,
            cx,
        );
    });

    let status_bar_seg = SegmentedControl::new(
        "ws-quake-statusbar-seg",
        vec![
            SegmentedItem::new(i18n.msg_shared(AppSettingsKey::WorkspaceQuakeStatusBarFull)),
            SegmentedItem::new(i18n.msg_shared(AppSettingsKey::WorkspaceQuakeStatusBarMinimal)),
            SegmentedItem::new(i18n.msg_shared(AppSettingsKey::WorkspaceQuakeStatusBarHidden)),
        ],
        layout.status_bar_mode.to_index(),
        ct,
    )
    .size(ControlSize::Xs)
    .compact()
    .pill_style(SegmentedPillStyle::Elevated)
    .disabled(!quake.enabled)
    .motion(*motion)
    .on_change(move |idx, window, cx| {
        status_bar_cb(
            CoreWorkspaceAction::SetQuakeStatusBarMode(QuakeStatusBarMode::from_index(idx)),
            window,
            cx,
        );
    });

    SettingsGroup::new(ct)
        .motion(*motion)
        .child(
            SettingRow::new(
                "ws-quake-preset-row",
                i18n.msg_shared(AppSettingsKey::WorkspaceQuakePresetLabel),
                ct,
            )
            .stacked(true)
            .disabled(!quake.enabled)
            .control(preset_chips)
            .motion(*motion),
        )
        .child(
            ToggleRow::new(
                "ws-quake-swap-bars",
                i18n.msg_shared(AppSettingsKey::WorkspaceQuakeSwapBarsTitle),
                swap_bars,
                ct,
            )
            .disabled(!quake.enabled)
            .group_position(GroupRowPosition::Middle)
            .motion(*motion)
            .on_toggle(move |window, cx| {
                swap_cb(
                    CoreWorkspaceAction::SetQuakeSwapBars(!swap_bars),
                    window,
                    cx,
                );
            }),
        )
        .child(
            ToggleRow::new(
                "ws-quake-compact-bars",
                i18n.msg_shared(AppSettingsKey::WorkspaceQuakeCompactBarsTitle),
                compact_bars,
                ct,
            )
            .disabled(!quake.enabled)
            .group_position(GroupRowPosition::Middle)
            .motion(*motion)
            .on_toggle(move |window, cx| {
                compact_cb(
                    CoreWorkspaceAction::SetQuakeCompactBars(!compact_bars),
                    window,
                    cx,
                );
            }),
        )
        .child(
            SettingRow::new(
                "ws-quake-tabbar-row",
                i18n.msg_shared(AppSettingsKey::WorkspaceQuakeTabBarLabel),
                ct,
            )
            .disabled(!quake.enabled)
            .control(tab_bar_seg)
            .motion(*motion),
        )
        .child(
            SettingRow::new(
                "ws-quake-statusbar-row",
                i18n.msg_shared(AppSettingsKey::WorkspaceQuakeStatusBarLabel),
                ct,
            )
            .disabled(!quake.enabled)
            .control(status_bar_seg)
            .motion(*motion),
        )
        .child(
            ToggleRow::new(
                "ws-quake-hide-win-controls",
                i18n.msg_shared(AppSettingsKey::WorkspaceQuakeHideWinControlsTitle),
                hide_win_ctrl,
                ct,
            )
            .disabled(!quake.enabled)
            .group_position(GroupRowPosition::Middle)
            .motion(*motion)
            .on_toggle(move |window, cx| {
                win_ctrl_cb(
                    CoreWorkspaceAction::SetQuakeHideWindowControls(!hide_win_ctrl),
                    window,
                    cx,
                );
            }),
        )
        .child(
            ToggleRow::new(
                "ws-quake-hide-toolbar",
                i18n.msg_shared(AppSettingsKey::WorkspaceQuakeHideToolbarTitle),
                hide_toolbar,
                ct,
            )
            .disabled(!quake.enabled)
            .group_position(GroupRowPosition::Middle)
            .motion(*motion)
            .on_toggle(move |window, cx| {
                toolbar_cb(
                    CoreWorkspaceAction::SetQuakeHideToolbarActions(!hide_toolbar),
                    window,
                    cx,
                );
            }),
        )
        .child(
            ToggleRow::new(
                "ws-quake-hide-sidebars",
                i18n.msg_shared(AppSettingsKey::WorkspaceQuakeHideSidebarsTitle),
                hide_sidebars,
                ct,
            )
            .disabled(!quake.enabled)
            .group_position(GroupRowPosition::Middle)
            .motion(*motion)
            .on_toggle(move |window, cx| {
                sidebars_cb(
                    CoreWorkspaceAction::SetQuakeHideSidebars(!hide_sidebars),
                    window,
                    cx,
                );
            }),
        )
        .child(
            ToggleRow::new(
                "ws-quake-hide-accessory",
                i18n.msg_shared(AppSettingsKey::WorkspaceQuakeHideAccessoryBarsTitle),
                hide_accessory,
                ct,
            )
            .disabled(!quake.enabled)
            .group_position(GroupRowPosition::Last)
            .motion(*motion)
            .on_toggle(move |window, cx| {
                accessory_cb(
                    CoreWorkspaceAction::SetQuakeHideAccessoryBars(!hide_accessory),
                    window,
                    cx,
                );
            }),
        )
        .into_any_element()
}

fn render_language_section(
    configured_locale: Option<Locale>,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreWorkspaceCallback,
) -> AnyElement {
    let comp = &theme.components;
    let active_locale = configured_locale.unwrap_or_else(|| i18n.locale());
    let badge = if configured_locale.is_none() {
        i18n.fmt_shared(AppSettingsKey::language_auto_hint(
            active_locale.native_name(),
        ))
    } else {
        SharedString::new_static(active_locale.native_name())
    };

    let available = Locale::available();
    let mut choices: Vec<Option<Locale>> = Vec::with_capacity(available.len() + 1);
    choices.push(None);
    let mut items: Vec<SegmentedItem> = Vec::with_capacity(available.len() + 1);
    items.push(SegmentedItem::new(
        i18n.msg_shared(CoreKey::LanguageFollowSystem),
    ));
    for loc in available {
        choices.push(Some(loc));
        items.push(SegmentedItem::new(loc.native_name()));
    }
    if let Some(configured) = configured_locale
        && !choices.contains(&Some(configured))
    {
        choices.push(Some(configured));
        items.push(SegmentedItem::new(configured.native_name()));
    }
    let active_idx = choices
        .iter()
        .position(|&c| c == configured_locale)
        .unwrap_or(0);
    let cb = Rc::clone(on_action);
    let segmented = SegmentedControl::new("ws-language-segmented", items, active_idx, comp)
        .size(ControlSize::Sm)
        .pill_style(SegmentedPillStyle::Elevated)
        .motion(*motion)
        .on_change(move |idx, window, cx| {
            if let Some(&choice) = choices.get(idx) {
                cb(CoreWorkspaceAction::SetLocale(choice), window, cx);
            }
        });

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(6.0))
        .child(
            SectionHeader::new(i18n.msg_shared(AppSettingsKey::LanguageSection), comp)
                .icon(IconName::Globe)
                .trailing(badge),
        )
        .child(
            SettingsGroup::new(comp).motion(*motion).child(
                div()
                    .w_full()
                    .px(ui_rem(comp.metrics.row_pad_x))
                    .py(ui_rem(comp.metrics.row_pad_y + 2.0))
                    .child(segmented),
            ),
        )
        .into_any_element()
}

/// Renders Core's fallback **AI & MCP** preferences tab when `pawsh.ai` is disabled or absent
/// (e.g. `--no-default-features`), keeping the local Pawsh MCP Server bridge always reachable.
#[allow(
    clippy::too_many_arguments,
    reason = "GPUI fallback tab threads MCP toggle state, theme, highlight state, and callback"
)]
pub(crate) fn render_mcp_server_fallback_tab(
    mcp_server_enabled: bool,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreWorkspaceCallback,
    highlight_target: Option<&SettingsHighlightTarget>,
    content_scroll: Option<&ScrollHandle>,
    viewport_bounds: Option<&Rc<Cell<Option<Bounds<Pixels>>>>>,
    pending_anchor_scroll: Option<&Rc<Cell<bool>>>,
    on_search_action: Option<&CoreSettingsSearchCallback>,
) -> AnyElement {
    let ct = &theme.components;
    let mcp_server_cb = Rc::clone(on_action);
    let mcp_server_group = SettingsGroup::new(ct).motion(*motion).child(
        ToggleRow::new(
            "ws-mcp-server-enabled",
            i18n.msg_shared(AppSettingsKey::WorkspaceMcpServerEnabledTitle),
            mcp_server_enabled,
            ct,
        )
        .subtitle(i18n.msg_shared(AppSettingsKey::WorkspaceMcpServerEnabledDesc))
        .group_position(GroupRowPosition::Only)
        .motion(*motion)
        .on_toggle(move |window, cx| {
            mcp_server_cb(
                CoreWorkspaceAction::SetMcpServerEnabled(!mcp_server_enabled),
                window,
                cx,
            );
        }),
    );

    let section = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(6.0))
        .child(
            SectionHeader::new(
                i18n.msg_shared(AppSettingsKey::WorkspaceSectionMcpServer),
                ct,
            )
            .icon(IconName::Server),
        )
        .child(mcp_server_group)
        .into_any_element();

    let wrapped = crate::core_settings::search::wrap_highlighted_section(
        "mcp_server",
        highlight_target,
        content_scroll,
        viewport_bounds,
        pending_anchor_scroll,
        i18n,
        theme,
        motion,
        on_search_action,
        section,
    );

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(14.0))
        .child(
            Banner::new(
                "ai-mcp-fallback-banner",
                i18n.msg_shared(AppSettingsKey::AiMcpFallbackNotice),
                ct,
            )
            .tone(Tone::Accent)
            .icon(IconName::Sparkles)
            .motion(*motion),
        )
        .child(wrapped)
        .into_any_element()
}

#[inline]
fn should_show_quake_details(
    quake_enabled: bool,
    effective_category: WorkspaceSettingsCategory,
    highlight_target: Option<&SettingsHighlightTarget>,
) -> bool {
    quake_enabled
        || effective_category == WorkspaceSettingsCategory::Quake
        || highlight_target
            .is_some_and(|h| matches!(h.anchor_id.as_str(), "quake_visor" | "quake_layout"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quake_details_expand_on_visor_or_layout_search_highlight_even_when_disabled() {
        assert!(!should_show_quake_details(
            false,
            WorkspaceSettingsCategory::All,
            None
        ));
        assert!(should_show_quake_details(
            true,
            WorkspaceSettingsCategory::All,
            None
        ));
        assert!(should_show_quake_details(
            false,
            WorkspaceSettingsCategory::Quake,
            None
        ));
        for anchor in ["quake_visor", "quake_layout"] {
            let hit = SettingsHighlightTarget {
                tab_id: TAB_WORKSPACE.to_string(),
                anchor_id: anchor.to_string(),
                title: "Quake".to_string(),
            };
            assert!(should_show_quake_details(
                false,
                WorkspaceSettingsCategory::All,
                Some(&hit)
            ));
        }
        let unrelated = SettingsHighlightTarget {
            tab_id: TAB_WORKSPACE.to_string(),
            anchor_id: "window_modes".to_string(),
            title: "Always on Top".to_string(),
        };
        assert!(!should_show_quake_details(
            false,
            WorkspaceSettingsCategory::All,
            Some(&unrelated)
        ));
    }
}
