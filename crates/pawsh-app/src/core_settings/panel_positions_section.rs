//! Core **Preferences -> Workspace & Window -> Panel Positions (Left / Right)** section (`P5.7`).
//!
//! Displays every currently active dockable side-panel / drawer plugin (`pawsh.ssh`,
//! `pawsh.containers`, `pawsh.tabs`, `pawsh.history`, `pawsh.snippets`, `pawsh.sftp`,
//! `pawsh.ai`, etc.) with a live `Left` / `Right` [`SegmentedControl`] and a one-click
//! **Reset Defaults** button when custom overrides exist.

use crate::core_settings::workspace_tab::{CoreWorkspaceAction, CoreWorkspaceCallback};
use crate::i18n::{AppSettingsKey, localized_plugin_name};
use gpui_kit::{AnyElement, IntoElement, ParentElement, Styled, div};
use pawsh_components::{
    Button, ButtonVariant, ControlSize, SectionHeader, SegmentedControl, SegmentedItem,
    SegmentedPillStyle, SettingRow, SettingsGroup,
};
use pawsh_config::SidePanelDock;
use pawsh_core::I18nSnapshot;
use pawsh_motion::MotionPolicy;
use pawsh_ui::icons::IconName;
use pawsh_ui::{DockableSidePanelDescriptor, I18nUiExt, ResolvedTheme, ui_rem};
use rustc_hash::FxHasher;
use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};
use std::rc::Rc;

#[inline]
fn panel_plugin_id_hash(id: &str) -> u64 {
    let mut hasher = FxHasher::default();
    id.hash(&mut hasher);
    hasher.finish()
}

/// Renders the **Panel Positions (Left / Right)** section for Preferences -> Workspace & Window.
pub fn render_panel_positions_section(
    dockable_panels: &[DockableSidePanelDescriptor],
    plugin_panel_docks: &BTreeMap<String, SidePanelDock>,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreWorkspaceCallback,
) -> AnyElement {
    let ct = &theme.components;

    let mut header = SectionHeader::new(
        i18n.msg_shared(AppSettingsKey::WorkspaceSectionPanelPositions),
        ct,
    )
    .icon(IconName::PanelLeft);

    if !plugin_panel_docks.is_empty() {
        let reset_cb = Rc::clone(on_action);
        header = header.trailing_element(
            Button::new(
                "ws-panel-docks-reset",
                i18n.msg_shared(AppSettingsKey::WorkspacePanelPositionsReset),
                ct,
            )
            .variant(ButtonVariant::Subtle)
            .size(ControlSize::Xs)
            .motion(*motion)
            .on_click(move |window, cx| {
                reset_cb(CoreWorkspaceAction::ResetPluginPanelDocks, window, cx);
            }),
        );
    }

    let mut group = SettingsGroup::new(ct).motion(*motion);
    let left_label = i18n.msg_shared(AppSettingsKey::WorkspacePanelDockLeft);
    let right_label = i18n.msg_shared(AppSettingsKey::WorkspacePanelDockRight);

    if dockable_panels.is_empty() {
        group = group.child(
            div()
                .w_full()
                .px(ui_rem(12.0))
                .py(ui_rem(10.0))
                .text_size(ui_rem(12.0))
                .text_color(ct.text_muted)
                .child(i18n.msg_shared(AppSettingsKey::WorkspacePanelPositionsEmpty)),
        );
    } else {
        for (idx, desc) in dockable_panels.iter().enumerate() {
            let pid = desc.plugin_id.as_str();
            let effective = plugin_panel_docks
                .get(pid)
                .copied()
                .unwrap_or(desc.default_dock);
            let label = localized_plugin_name(pid, pid, i18n);
            let id_hash = panel_plugin_id_hash(pid);
            let pid_owned = pid.to_string();
            let cb = Rc::clone(on_action);

            let seg = SegmentedControl::new(
                ("ws-panel-dock-seg", id_hash),
                vec![
                    SegmentedItem::new(left_label.clone()),
                    SegmentedItem::new(right_label.clone()),
                ],
                effective.to_index(),
                ct,
            )
            .size(ControlSize::Xs)
            .compact()
            .pill_style(SegmentedPillStyle::Elevated)
            .a11y_label(label.clone())
            .motion(*motion)
            .on_change(move |selected, window, cx| {
                cb(
                    CoreWorkspaceAction::SetPluginPanelDock {
                        plugin_id: pid_owned.clone(),
                        dock: SidePanelDock::from_index(selected),
                    },
                    window,
                    cx,
                );
            });

            let mut row = SettingRow::new(("ws-panel-dock-row", id_hash), label, ct)
                .control(seg)
                .motion(*motion);
            if idx == 0 {
                row = row.subtitle(i18n.msg_shared(AppSettingsKey::WorkspacePanelPositionsDesc));
            }
            group = group.child(row);
        }
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(6.0))
        .child(header)
        .child(group)
        .into_any_element()
}
