//! Core **Preferences -> Workspace & Window** tab (`P0.6` & `P2.6`).
//!
//! Exposes:
//! - Workspace Session Restoration (`restore_workspace`, `restore_window_bounds`,
//!   `max_closed_tab_history`)
//! - Window Modes (`always_on_top`, `minimize_to_tray`, Quake drop-down visor edge/height/blur)
//! - Terminal Audio Bell mode (`Off` / `System`)

use gpui::{AnyElement, FontWeight, IntoElement, ParentElement, Styled, div, px};
use pawsh_components::{
    Card, ControlSize, Divider, SectionHeader, SegmentedControl, SegmentedItem, SegmentedPillStyle,
    ToggleRow,
};
use pawsh_config::{AudioBellMode, QuakeEdge, WindowSettings, WorkspaceSettings};
use pawsh_core::I18nSnapshot;
use pawsh_motion::MotionPolicy;
use pawsh_ui::ResolvedTheme;
use pawsh_ui::icons::IconName;
use std::rc::Rc;

/// Canonical slug for Core's built-in `Workspace & Window` preferences tab.
pub const TAB_WORKSPACE: &str = "workspace";

const CLOSED_TAB_PRESETS: [usize; 4] = [10, 20, 50, 100];
const QUAKE_HEIGHT_PRESETS: [u8; 4] = [30, 40, 50, 65];

/// Actions emitted by Core's `Workspace & Window` preferences tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(clippy::enum_variant_names)]
pub enum CoreWorkspaceAction {
    SetRestoreWorkspace(bool),
    SetRestoreWindowBounds(bool),
    SetMaxClosedTabHistory(usize),
    SetAlwaysOnTop(bool),
    SetMinimizeToTray(bool),
    SetQuakeEnabled(bool),
    SetQuakeEdge(QuakeEdge),
    SetQuakeHeightPercent(u8),
    SetQuakeHideOnBlur(bool),
    SetAudioBellSystem(bool),
}

pub type CoreWorkspaceCallback = Rc<dyn Fn(CoreWorkspaceAction, &mut gpui::Window, &mut gpui::App)>;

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
#[allow(clippy::too_many_arguments)]
pub fn render_workspace_tab(
    workspace: &WorkspaceSettings,
    window_cfg: &WindowSettings,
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
    .pill_style(SegmentedPillStyle::Elevated)
    .motion(*motion)
    .on_change(move |idx, window, cx| {
        if let Some(&cap) = CLOSED_TAB_PRESETS.get(idx) {
            hist_cb(CoreWorkspaceAction::SetMaxClosedTabHistory(cap), window, cx);
        }
    });

    // 2. Window Modes section
    let always_on_top = window_cfg.always_on_top;
    let minimize_to_tray = window_cfg.minimize_to_tray;
    let top_cb = Rc::clone(on_action);
    let tray_cb = Rc::clone(on_action);
    let bell_cb = Rc::clone(on_action);
    let bell_enabled = !matches!(audio_bell, AudioBellMode::Off);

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
            SegmentedItem::new(i18n.t("core.workspace.quake.edge.top").into_owned()),
            SegmentedItem::new(i18n.t("core.workspace.quake.edge.bottom").into_owned()),
            SegmentedItem::new(i18n.t("core.workspace.quake.edge.left").into_owned()),
            SegmentedItem::new(i18n.t("core.workspace.quake.edge.right").into_owned()),
        ],
        edge_idx,
        ct,
    )
    .size(ControlSize::Xs)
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
    .pill_style(SegmentedPillStyle::Elevated)
    .disabled(!quake.enabled)
    .motion(*motion)
    .on_change(move |idx, window, cx| {
        if let Some(&pct) = QUAKE_HEIGHT_PRESETS.get(idx) {
            quake_height_cb(CoreWorkspaceAction::SetQuakeHeightPercent(pct), window, cx);
        }
    });

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(
            SectionHeader::new(i18n.t("core.workspace.section.session").into_owned(), ct)
                .icon(IconName::Layers),
        )
        .child(
            ToggleRow::new(
                "ws-restore-workspace",
                i18n.t("core.workspace.restore.title").into_owned(),
                workspace.restore_workspace,
                ct,
            )
            .subtitle(i18n.t("core.workspace.restore.subtitle").into_owned())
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
                i18n.t("core.workspace.restore_bounds.title").into_owned(),
                workspace.restore_window_bounds,
                ct,
            )
            .subtitle(
                i18n.t("core.workspace.restore_bounds.subtitle")
                    .into_owned(),
            )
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
            Card::new(ct).padding(10.0).motion(*motion).child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(ct.text)
                                    .child(
                                        i18n.t("core.workspace.closed_history.title").into_owned(),
                                    ),
                            )
                            .child(
                                div().text_size(px(10.5)).text_color(ct.text_muted).child(
                                    i18n.t("core.workspace.closed_history.subtitle")
                                        .into_owned(),
                                ),
                            ),
                    )
                    .child(hist_seg),
            ),
        )
        .child(Divider::horizontal(ct))
        .child(
            SectionHeader::new(i18n.t("core.workspace.section.window").into_owned(), ct)
                .icon(IconName::Maximize),
        )
        .child(
            ToggleRow::new(
                "ws-always-on-top",
                i18n.t("core.workspace.always_on_top.title").into_owned(),
                window_cfg.always_on_top,
                ct,
            )
            .subtitle(i18n.t("core.workspace.always_on_top.subtitle").into_owned())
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
                i18n.t("core.workspace.minimize_to_tray.title").into_owned(),
                window_cfg.minimize_to_tray,
                ct,
            )
            .subtitle(
                i18n.t("core.workspace.minimize_to_tray.subtitle")
                    .into_owned(),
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
                i18n.t("core.workspace.audio_bell.title").into_owned(),
                bell_enabled,
                ct,
            )
            .subtitle(i18n.t("core.workspace.audio_bell.subtitle").into_owned())
            .motion(*motion)
            .on_toggle(move |window, cx| {
                bell_cb(
                    CoreWorkspaceAction::SetAudioBellSystem(!bell_enabled),
                    window,
                    cx,
                );
            }),
        )
        .child(Divider::horizontal(ct))
        .child(
            SectionHeader::new(i18n.t("core.workspace.section.quake").into_owned(), ct)
                .icon(IconName::Terminal),
        )
        .child(
            ToggleRow::new(
                "ws-quake-enabled",
                i18n.t("core.workspace.quake.enabled.title").into_owned(),
                quake.enabled,
                ct,
            )
            .subtitle(i18n.t("core.workspace.quake.enabled.subtitle").into_owned())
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
            Card::new(ct).padding(10.0).motion(*motion).child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(ct.text)
                                    .child(i18n.t("core.workspace.quake.edge.label").into_owned()),
                            )
                            .child(edge_seg),
                    )
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(ct.text)
                                    .child(
                                        i18n.t("core.workspace.quake.height.label").into_owned(),
                                    ),
                            )
                            .child(height_seg),
                    ),
            ),
        )
        .child(
            ToggleRow::new(
                "ws-quake-hide-blur",
                i18n.t("core.workspace.quake.hide_on_blur.title")
                    .into_owned(),
                quake.hide_on_blur,
                ct,
            )
            .subtitle(
                i18n.t("core.workspace.quake.hide_on_blur.subtitle")
                    .into_owned(),
            )
            .disabled(!quake.enabled)
            .motion(*motion)
            .on_toggle(move |window, cx| {
                quake_blur_cb(
                    CoreWorkspaceAction::SetQuakeHideOnBlur(!quake_hide_on_blur),
                    window,
                    cx,
                );
            }),
        )
        .into_any_element()
}
