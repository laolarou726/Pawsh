//! Core **Preferences -> Workspace & Window** tab (`P0.6` & `P2.6`).
//!
//! Exposes:
//! - Workspace Session Restoration (`restore_workspace`, `restore_window_bounds`,
//!   `max_closed_tab_history`)
//! - Window Modes (`always_on_top`, `minimize_to_tray`, Quake drop-down visor edge/height/blur)
//! - Terminal Audio Bell mode (`Off` / `System`)

use crate::i18n::AppSettingsKey;
use gpui_kit::{AnyElement, IntoElement, ParentElement, Styled, div, px};
use pawsh_components::{
    Chip, ControlSize, SectionHeader, SegmentedControl, SegmentedItem, SegmentedPillStyle,
    SettingRow, SettingsGroup, ToggleRow,
};
use pawsh_config::{
    ActiveSessionsDisplay, AudioBellMode, QuakeEdge, QuakeLayoutPreset, QuakeMonitor,
    QuakeStatusBarMode, QuakeTabBarMode, WindowSettings, WorkspaceSettings,
};
use pawsh_core::I18nSnapshot;
use pawsh_motion::MotionPolicy;
use pawsh_ui::icons::IconName;
use pawsh_ui::{I18nUiExt, ResolvedTheme};
use std::rc::Rc;

/// Canonical slug for Core's built-in `Workspace & Window` preferences tab.
pub const TAB_WORKSPACE: &str = "workspace";

const CLOSED_TAB_PRESETS: [usize; 4] = [10, 20, 50, 100];
const QUAKE_HEIGHT_PRESETS: [u8; 4] = [30, 40, 50, 65];
const QUAKE_WIDTH_PRESETS: [u8; 4] = [60, 75, 90, 100];
const QUAKE_MARGIN_PRESETS: [u8; 4] = [0, 8, 16, 24];

/// Actions emitted by Core's `Workspace & Window` preferences tab.
#[derive(Clone, Debug, PartialEq, Eq)]
#[allow(
    clippy::enum_variant_names,
    reason = "all workspace preference actions share the Set* imperative naming convention"
)]
pub enum CoreWorkspaceAction {
    SetRestoreWorkspace(bool),
    SetRestoreWindowBounds(bool),
    SetMaxClosedTabHistory(usize),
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
    ApplyQuakeLayoutPreset(QuakeLayoutPreset),
    SetQuakeSwapBars(bool),
    SetQuakeCompactBars(bool),
    SetQuakeTabBarMode(QuakeTabBarMode),
    SetQuakeStatusBarMode(QuakeStatusBarMode),
    SetQuakeHideWindowControls(bool),
    SetQuakeHideToolbarActions(bool),
    SetQuakeHideSidebars(bool),
    SetQuakeHideAccessoryBars(bool),
    SetAudioBellSystem(bool),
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
    reason = "GPUI workspace settings tab threads independent config slices, theme, and callback"
)]
pub fn render_workspace_tab(
    workspace: &WorkspaceSettings,
    window_cfg: &WindowSettings,
    active_sessions_display: ActiveSessionsDisplay,
    audio_bell: &AudioBellMode,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreWorkspaceCallback,
) -> AnyElement {
    let ct = &theme.components;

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

    // 2. Window Modes & Active Sessions Display section
    let always_on_top = window_cfg.always_on_top;
    let minimize_to_tray = window_cfg.minimize_to_tray;
    let sessions_disp_cb = Rc::clone(on_action);
    let top_cb = Rc::clone(on_action);
    let tray_cb = Rc::clone(on_action);
    let bell_cb = Rc::clone(on_action);
    let bell_enabled = !matches!(audio_bell, AudioBellMode::Off);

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

    // 4. Quake UI Layout section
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
        .gap(px(6.0))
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

    let session_group = SettingsGroup::new(ct)
        .motion(*motion)
        .child(
            ToggleRow::new(
                "ws-restore-workspace",
                i18n.msg_shared(AppSettingsKey::WorkspaceRestoreTitle),
                workspace.restore_workspace,
                ct,
            )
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
            .motion(*motion)
            .on_toggle(move |window, cx| {
                bounds_cb(
                    CoreWorkspaceAction::SetRestoreWindowBounds(!restore_bounds),
                    window,
                    cx,
                );
            }),
        )
        .child(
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
            ToggleRow::new(
                "ws-always-on-top",
                i18n.msg_shared(AppSettingsKey::WorkspaceAlwaysOnTopTitle),
                window_cfg.always_on_top,
                ct,
            )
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
            .motion(*motion)
            .on_toggle(move |window, cx| {
                tray_cb(
                    CoreWorkspaceAction::SetMinimizeToTray(!minimize_to_tray),
                    window,
                    cx,
                );
            }),
        )
        .child(
            ToggleRow::new(
                "ws-audio-bell",
                i18n.msg_shared(AppSettingsKey::WorkspaceAudioBellTitle),
                bell_enabled,
                ct,
            )
            .motion(*motion)
            .on_toggle(move |window, cx| {
                bell_cb(
                    CoreWorkspaceAction::SetAudioBellSystem(!bell_enabled),
                    window,
                    cx,
                );
            }),
        );

    let quake_group = SettingsGroup::new(ct)
        .motion(*motion)
        .child(
            ToggleRow::new(
                "ws-quake-enabled",
                i18n.msg_shared(AppSettingsKey::WorkspaceQuakeEnabledTitle),
                quake.enabled,
                ct,
            )
            .motion(*motion)
            .on_toggle(move |window, cx| {
                quake_en_cb(
                    CoreWorkspaceAction::SetQuakeEnabled(!quake_enabled),
                    window,
                    cx,
                );
            }),
        )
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
            .motion(*motion)
            .on_toggle(move |window, cx| {
                quake_blur_cb(
                    CoreWorkspaceAction::SetQuakeHideOnBlur(!quake_hide_on_blur),
                    window,
                    cx,
                );
            }),
        );

    let quake_layout_group = SettingsGroup::new(ct)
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
            .motion(*motion)
            .on_toggle(move |window, cx| {
                accessory_cb(
                    CoreWorkspaceAction::SetQuakeHideAccessoryBars(!hide_accessory),
                    window,
                    cx,
                );
            }),
        );

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(14.0))
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(
                    SectionHeader::new(
                        i18n.msg_shared(AppSettingsKey::WorkspaceSectionSession),
                        ct,
                    )
                    .icon(IconName::PanelTop),
                )
                .child(session_group),
        )
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(
                    SectionHeader::new(i18n.msg_shared(AppSettingsKey::WorkspaceSectionWindow), ct)
                        .icon(IconName::AppWindow),
                )
                .child(window_group),
        )
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(
                    SectionHeader::new(i18n.msg_shared(AppSettingsKey::WorkspaceSectionQuake), ct)
                        .icon(IconName::PanelTopOpen),
                )
                .child(quake_group),
        )
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(
                    SectionHeader::new(
                        i18n.msg_shared(AppSettingsKey::WorkspaceSectionQuakeLayout),
                        ct,
                    )
                    .icon(IconName::LayoutGrid),
                )
                .child(quake_layout_group),
        )
        .into_any_element()
}
