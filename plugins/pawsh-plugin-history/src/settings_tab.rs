//! Preferences -> History Panel settings tab for `pawsh.history`.

use crate::i18n::HistoryPanelKey;
use crate::state::{HistoryPanelConfig, HistoryPanelMessage, HistoryScopeFilter};
use crate::{PLUGIN_ID, TAB_HISTORY_PANEL};
use gpui_kit::{AnyElement, IntoElement, ParentElement, Styled, div};
use pawsh_config::SidePanelDock;
use pawsh_plugin_api::{PluginActions, SettingsSearchItem};
use pawsh_ui::components::{
    ControlSize, SectionHeader, SegmentedControl, SegmentedItem, SegmentedPillStyle, SettingRow,
    SettingsGroup, ToggleRow,
};
use pawsh_ui::ui_rem;
use pawsh_ui::{HostActionSink, IconName, WorkspaceRenderView};
use std::rc::Rc;

const ACTIONS: PluginActions = PluginActions::new(PLUGIN_ID);
const VISIBLE_ROW_PRESETS: [usize; 4] = [50, 150, 300, 500];

fn nearest_row_preset_idx(val: usize) -> usize {
    VISIBLE_ROW_PRESETS
        .iter()
        .enumerate()
        .min_by_key(|(_, p)| p.abs_diff(val))
        .map_or(1, |(i, _)| i)
}

/// Renders the Preferences -> History Panel settings tab.
pub fn render_settings_tab(
    config: &HistoryPanelConfig,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let motion = view.effective_motion();
    let effective_dock = view.effective_panel_dock(PLUGIN_ID, crate::DEFAULT_PANEL_DOCK);

    let dock_sink = Rc::clone(sink);
    let dock_seg = SegmentedControl::new(
        "history-panel-settings-dock-seg",
        vec![
            SegmentedItem::new(view.msg(HistoryPanelKey::DockLeft)),
            SegmentedItem::new(view.msg(HistoryPanelKey::DockRight)),
        ],
        effective_dock.to_index(),
        ct,
    )
    .size(ControlSize::Sm)
    .compact()
    .pill_style(SegmentedPillStyle::Elevated)
    .a11y_label(view.msg(HistoryPanelKey::SettingsDockSideTitle))
    .motion(motion)
    .on_change(move |idx, window, cx| {
        let dock = SidePanelDock::from_index(idx);
        dock_sink(
            ACTIONS.message(HistoryPanelMessage::SetDefaultDock(dock)),
            window,
            cx,
        );
    });

    let scope_sink = Rc::clone(sink);
    let scope_seg = SegmentedControl::new(
        "history-panel-settings-scope-seg",
        vec![
            SegmentedItem::new(view.msg(HistoryPanelKey::ScopeAll)),
            SegmentedItem::new(view.msg(HistoryPanelKey::ScopeLocal)),
            SegmentedItem::new(view.msg(HistoryPanelKey::ScopeRemote)),
            SegmentedItem::new(view.msg(HistoryPanelKey::ScopeThisHost)),
        ],
        match config.default_scope {
            HistoryScopeFilter::Local => 1,
            HistoryScopeFilter::Remote => 2,
            HistoryScopeFilter::ThisHost => 3,
            HistoryScopeFilter::All
            | HistoryScopeFilter::ThisCwd
            | HistoryScopeFilter::FailedOnly => 0,
        },
        ct,
    )
    .size(ControlSize::Xs)
    .compact()
    .pill_style(SegmentedPillStyle::Elevated)
    .a11y_label(view.msg(HistoryPanelKey::SettingsDefaultScopeTitle))
    .motion(motion)
    .on_change(move |idx, window, cx| {
        let scope = match idx {
            1 => HistoryScopeFilter::Local,
            2 => HistoryScopeFilter::Remote,
            3 => HistoryScopeFilter::ThisHost,
            _ => HistoryScopeFilter::All,
        };
        scope_sink(
            ACTIONS.message(HistoryPanelMessage::SetDefaultScope(scope)),
            window,
            cx,
        );
    });

    let rows_sink = Rc::clone(sink);
    let rows_seg = SegmentedControl::new(
        "history-panel-settings-rows-seg",
        VISIBLE_ROW_PRESETS
            .iter()
            .map(|n| SegmentedItem::new(n.to_string()))
            .collect(),
        nearest_row_preset_idx(config.max_visible_rows),
        ct,
    )
    .size(ControlSize::Xs)
    .compact()
    .pill_style(SegmentedPillStyle::Elevated)
    .a11y_label(view.msg(HistoryPanelKey::SettingsMaxRowsTitle))
    .motion(motion)
    .on_change(move |idx, window, cx| {
        if let Some(&cap) = VISIBLE_ROW_PRESETS.get(idx) {
            rows_sink(
                ACTIONS.message(HistoryPanelMessage::SetMaxVisibleRows(cap)),
                window,
                cx,
            );
        }
    });

    let layout_group = SettingsGroup::new(ct)
        .motion(motion)
        .child(
            SettingRow::new(
                "history-panel-dock-row",
                view.msg(HistoryPanelKey::SettingsDockSideTitle),
                ct,
            )
            .subtitle(view.msg(HistoryPanelKey::SettingsDockSideDesc))
            .control(dock_seg)
            .motion(motion),
        )
        .child(
            SettingRow::new(
                "history-panel-scope-row",
                view.msg(HistoryPanelKey::SettingsDefaultScopeTitle),
                ct,
            )
            .subtitle(view.msg(HistoryPanelKey::SettingsDefaultScopeDesc))
            .stacked(true)
            .control(scope_seg)
            .motion(motion),
        )
        .child(
            SettingRow::new(
                "history-panel-rows-row",
                view.msg(HistoryPanelKey::SettingsMaxRowsTitle),
                ct,
            )
            .subtitle(view.msg(HistoryPanelKey::SettingsMaxRowsDesc))
            .control(rows_seg)
            .motion(motion),
        );

    let remote_enabled = config.allow_remote_fetch;
    let remote_sink = Rc::clone(sink);
    let remote_group = SettingsGroup::new(ct).motion(motion).child(
        ToggleRow::new(
            "history-panel-remote-fetch-toggle",
            view.msg(HistoryPanelKey::SettingsRemoteFetchTitle),
            remote_enabled,
            ct,
        )
        .subtitle(view.msg(HistoryPanelKey::SettingsRemoteFetchDesc))
        .motion(motion)
        .on_toggle(move |window, cx| {
            remote_sink(
                ACTIONS.message(HistoryPanelMessage::SetAllowRemoteFetch(!remote_enabled)),
                window,
                cx,
            );
        }),
    );

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(14.0))
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(ui_rem(6.0))
                .child(
                    SectionHeader::new(view.msg(HistoryPanelKey::SettingsSectionLayout), ct)
                        .icon(IconName::PanelRight),
                )
                .child(layout_group),
        )
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(ui_rem(6.0))
                .child(
                    SectionHeader::new(view.msg(HistoryPanelKey::SettingsSectionRemote), ct)
                        .icon(IconName::Server),
                )
                .child(remote_group),
        )
        .into_any_element()
}

/// Structured searchable entries contributed to Core's Preferences global search bar.
pub fn build_settings_search_items() -> Vec<SettingsSearchItem> {
    vec![
        SettingsSearchItem::new(
            TAB_HISTORY_PANEL,
            HistoryPanelKey::SettingsDockSideTitle.key(),
        )
        .with_section(HistoryPanelKey::SettingsSectionLayout.key())
        .with_description(HistoryPanelKey::SettingsDockSideDesc.key())
        .with_keywords([
            HistoryPanelKey::DockLeft.key(),
            HistoryPanelKey::DockRight.key(),
            "history",
            "side panel",
            "dock",
            "left",
            "right",
        ]),
        SettingsSearchItem::new(
            TAB_HISTORY_PANEL,
            HistoryPanelKey::SettingsDefaultScopeTitle.key(),
        )
        .with_section(HistoryPanelKey::SettingsSectionLayout.key())
        .with_description(HistoryPanelKey::SettingsDefaultScopeDesc.key())
        .with_keywords([
            HistoryPanelKey::ScopeLocal.key(),
            HistoryPanelKey::ScopeRemote.key(),
            HistoryPanelKey::SettingsMaxRowsTitle.key(),
        ]),
        SettingsSearchItem::new(
            TAB_HISTORY_PANEL,
            HistoryPanelKey::SettingsRemoteFetchTitle.key(),
        )
        .with_section(HistoryPanelKey::SettingsSectionRemote.key())
        .with_description(HistoryPanelKey::SettingsRemoteFetchDesc.key())
        .with_keywords([
            "ssh",
            "remote history",
            "zsh_history",
            "bash_history",
            "fish",
        ]),
    ]
}
