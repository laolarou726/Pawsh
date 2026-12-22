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
    ControlSize, SectionHeader, SegmentedControl, SegmentedItem, SegmentedPillStyle, SettingRow,
    SettingsGroup, ToggleRow,
};
use pawsh_config::{
    ActiveSessionsDisplay, AudioBellMode, QuakeEdge, WindowSettings, WorkspaceSettings,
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

/// Actions emitted by Core's `Workspace & Window` preferences tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
    SetQuakeHideOnBlur(bool),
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
            .subtitle(i18n.msg_shared(AppSettingsKey::WorkspaceQuakeEnabledSubtitle))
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
        .into_any_element()
}
