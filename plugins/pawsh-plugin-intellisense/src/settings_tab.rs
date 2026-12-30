//! Preferences -> IntelliSense settings tab renderer (100% localized EN & zh-CN).
//!
//! Renders the IntelliSense settings drawer using [`pawsh_ui::DensityMetrics`] and [`ui_rem`]
//! tokens for full scaling across `1.0x`/`1.5x`, `Comfortable`/`Compact`, Dark/Light, and all
//! 4 High Contrast themes. Includes environment filtering, live context suggestions, parameter
//! hints, external Fig/withfig JSON completion specs, opt-in SHA-256 checksum-verified Community
//! Spec Pack management, and remote SSH IntelliSense controls.

pub use crate::config::{
    CONFIG_KEY_COMMUNITY_PACK_MANIFEST_URL, CONFIG_KEY_ENABLE_FIG_SPECS,
    CONFIG_KEY_ENABLE_LIVE_CONTEXT, CONFIG_KEY_FILTER_BY_ENVIRONMENT,
    CONFIG_KEY_SHOW_PARAMETER_HINTS, IntelliSenseConfig,
};
use crate::fig_specs::{FigLoadReport, PackDownloadStatus};
use crate::i18n::IntellisenseKey;
use crate::{IntelliSenseMsg, PLUGIN_ID};
use gpui_kit::{AnyElement, FontWeight, IntoElement, ParentElement, Styled, div};
use pawsh_plugin_api::{HostAction, SettingsBadgeTone, SettingsSubSectionDescriptor};
use pawsh_ui::components::{
    Badge, Button, ButtonVariant, Card, Elevation, GroupRowPosition, SectionHeader,
    SegmentedControl, SegmentedItem, SettingRow, SettingsGroup, TextEditState, TextInput,
    ToggleRow, Tone,
};
use pawsh_ui::ui_rem;
use pawsh_ui::{ControlSize, HostActionSink, IconName, WorkspaceRenderView, render_icon};
use std::rc::Rc;

/// Unified IntelliSense plugin configuration alias (canonical definition in [`crate::config::IntelliSenseConfig`]).
pub type IntelliSenseConfigV2 = IntelliSenseConfig;

/// Callback invoked whenever a settings control updates [`IntelliSenseConfigV2`].
pub type SettingsUpdateCallback =
    Rc<dyn Fn(IntelliSenseConfigV2, &mut gpui_kit::Window, &mut gpui_kit::App)>;

/// Maximum number of per-file external Fig spec load errors shown inline in Preferences.
const MAX_INLINE_SPEC_ERRORS: usize = 3;

/// Sub-menu slug for General & Display settings.
pub const SUB_GENERAL: &str = "general";
/// Sub-menu slug for Completion Sources & Remote SSH settings.
pub const SUB_SOURCES: &str = "sources";
/// Sub-menu slug for External Fig Specs & Community Pack settings.
pub const SUB_SPECS: &str = "specs";
/// Sub-menu slug for History Maintenance controls.
pub const SUB_MAINTENANCE: &str = "maintenance";

/// Counts how many of the 5 core local completion sources are currently enabled.
#[must_use]
pub fn active_sources_count(config: &IntelliSenseConfigV2) -> usize {
    usize::from(config.enable_specs)
        + usize::from(config.filter_by_environment)
        + usize::from(config.enable_live_context)
        + usize::from(config.enable_history)
        + usize::from(config.enable_paths)
}

/// Builds macOS-style secondary sub-menu topics for the `IntelliSense` tab.
#[must_use]
pub fn build_sub_sections(
    config: &IntelliSenseConfigV2,
    history_count: usize,
    report: &FigLoadReport,
    view: &WorkspaceRenderView<'_>,
) -> Vec<SettingsSubSectionDescriptor> {
    use IntellisenseKey as K;

    let general_badge = if !config.enabled {
        (
            view.msg(K::SettingsOverviewOff).to_string(),
            SettingsBadgeTone::Neutral,
        )
    } else if config.auto_trigger {
        (
            view.msg(K::SettingsTriggerModeAuto).to_string(),
            SettingsBadgeTone::Accent,
        )
    } else {
        (
            view.msg(K::SettingsTriggerModeManual).to_string(),
            SettingsBadgeTone::Neutral,
        )
    };

    let sources_count = active_sources_count(config);
    let sources_tone = if config.enabled && sources_count > 0 {
        SettingsBadgeTone::Success
    } else {
        SettingsBadgeTone::Neutral
    };

    let (specs_badge, specs_tone) = if report.is_loading {
        (
            view.msg(K::SettingsFigSpecsLoading).to_string(),
            SettingsBadgeTone::Neutral,
        )
    } else if let Some(pack) = report.community_pack.as_ref() {
        (
            view.fmt(K::overview_pack(pack.version.as_str()))
                .to_string(),
            SettingsBadgeTone::Success,
        )
    } else {
        (
            view.fmt(K::overview_specs(report.loaded_count)).to_string(),
            if report.loaded_count > 0 && config.enable_fig_specs {
                SettingsBadgeTone::Accent
            } else {
                SettingsBadgeTone::Neutral
            },
        )
    };

    vec![
        SettingsSubSectionDescriptor::new(
            SUB_GENERAL,
            K::SettingsSubGeneralTitle.key(),
            K::SettingsSubGeneralDesc.key(),
        )
        .with_icon_path(IconName::Lightbulb.asset_path())
        .with_badge(general_badge.0, general_badge.1)
        .with_keywords([
            K::SettingsEnabledLabel.key(),
            K::SettingsTriggerModeLabel.key(),
            K::SettingsMinPrefixLabel.key(),
            K::SettingsMaxItemsLabel.key(),
            K::SettingsShowDescriptionsLabel.key(),
            K::SettingsShowParamHintsLabel.key(),
        ]),
        SettingsSubSectionDescriptor::new(
            SUB_SOURCES,
            K::SettingsSubSourcesTitle.key(),
            K::SettingsSubSourcesDesc.key(),
        )
        .with_icon_path(IconName::Sliders.asset_path())
        .with_badge(format!("{sources_count}/5"), sources_tone)
        .with_keywords([
            K::SettingsSpecsLabel.key(),
            K::SettingsFilterByEnvLabel.key(),
            K::SettingsLiveContextLabel.key(),
            K::SettingsHistoryLabel.key(),
            K::SettingsPathsLabel.key(),
            K::SettingsRemotePathsLabel.key(),
            K::SettingsRemoteHistoryLabel.key(),
        ]),
        SettingsSubSectionDescriptor::new(
            SUB_SPECS,
            K::SettingsSubSpecsTitle.key(),
            K::SettingsSubSpecsDesc.key(),
        )
        .with_icon_path(IconName::Package.asset_path())
        .with_badge(specs_badge, specs_tone)
        .with_keywords([
            K::SettingsFigSpecsLabel.key(),
            K::SettingsCommunityPackManifestLabel.key(),
            "fig",
            "withfig",
            "community",
            "sha256",
        ]),
        SettingsSubSectionDescriptor::new(
            SUB_MAINTENANCE,
            K::SettingsSubMaintenanceTitle.key(),
            K::SettingsSubMaintenanceDesc.key(),
        )
        .with_icon_path(IconName::History.asset_path())
        .with_badge(
            view.fmt(K::history_count(history_count)).to_string(),
            SettingsBadgeTone::Neutral,
        )
        .with_keywords([
            K::SettingsActionReloadHistory.key(),
            K::SettingsActionClearHistory.key(),
        ]),
    ]
}

/// Renders the compact Level-1 status summary card displayed above sub-menu rows.
pub fn render_intellisense_overview_header(
    config: &IntelliSenseConfigV2,
    history_count: usize,
    report: &FigLoadReport,
    view: &WorkspaceRenderView<'_>,
) -> AnyElement {
    use IntellisenseKey as K;
    let ct = &view.theme.components;
    let motion = view.effective_motion();

    let status_label = view.msg(if config.enabled {
        K::SettingsOverviewOn
    } else {
        K::SettingsOverviewOff
    });
    let status_tone = if config.enabled {
        Tone::Success
    } else {
        Tone::Neutral
    };
    let trigger_label = view.msg(if config.auto_trigger {
        K::SettingsTriggerModeAuto
    } else {
        K::SettingsTriggerModeManual
    });
    let sources_count = active_sources_count(config);

    let mut stats = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(ui_rem(6.0))
        .child(
            Badge::new(trigger_label, ct)
                .tone(if config.enabled {
                    Tone::Accent
                } else {
                    Tone::Neutral
                })
                .size(ControlSize::Xs),
        )
        .child(
            Badge::new(view.fmt(K::overview_sources(sources_count, 5usize)), ct)
                .tone(Tone::Neutral)
                .size(ControlSize::Xs),
        )
        .child(
            Badge::new(view.fmt(K::overview_specs(report.loaded_count)), ct)
                .tone(Tone::Neutral)
                .size(ControlSize::Xs),
        );

    if let Some(pack) = report.community_pack.as_ref() {
        stats = stats.child(
            Badge::new(view.fmt(K::overview_pack(pack.version.as_str())), ct)
                .tone(Tone::Success)
                .size(ControlSize::Xs),
        );
    }

    stats = stats.child(
        Badge::new(view.fmt(K::history_count(history_count)), ct)
            .tone(Tone::Neutral)
            .size(ControlSize::Xs),
    );

    Card::new(ct)
        .elevation(Elevation::Flat)
        .padding(12.0)
        .gap(8.0)
        .motion(motion)
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(ui_rem(8.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(ui_rem(0.0))
                        .flex()
                        .items_center()
                        .gap(ui_rem(8.0))
                        .child(render_icon(
                            IconName::Lightbulb,
                            15.0,
                            if config.enabled {
                                ct.accent
                            } else {
                                ct.text_muted
                            },
                        ))
                        .child(
                            div()
                                .min_w(ui_rem(0.0))
                                .text_size(ui_rem(12.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(ct.text)
                                .truncate()
                                .child(view.msg(K::SettingsTabLabel)),
                        ),
                )
                .child(
                    Badge::new(status_label, ct)
                        .tone(status_tone)
                        .size(ControlSize::Sm),
                ),
        )
        .child(stats)
        .into_any_element()
}

/// Renders a single drilled-in sub-section of the `IntelliSense` tab in Sub-Menu mode.
pub fn render_intellisense_settings_sub_section(
    sub_section_id: &str,
    config: &IntelliSenseConfigV2,
    history_count: usize,
    external: &ExternalSpecsUiState<'_>,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
    on_update: &SettingsUpdateCallback,
) -> AnyElement {
    let ct = &view.theme.components;
    let m = view.density();
    let section_gap = ui_rem(m.scale_custom_gap(14.0, 10.0));
    let group_gap = ui_rem(m.scale_custom_gap(6.0, 4.0));
    let wrap = |header: SectionHeader, body: AnyElement| {
        div()
            .w_full()
            .min_w(ui_rem(0.0))
            .flex()
            .flex_col()
            .gap(group_gap)
            .child(header)
            .child(body)
    };

    match sub_section_id {
        SUB_GENERAL => wrap(
            SectionHeader::new(view.msg(IntellisenseKey::SettingsSectionGeneral), ct)
                .icon(IconName::Lightbulb),
            render_general_group(config, view, on_update),
        )
        .into_any_element(),
        SUB_SOURCES => div()
            .w_full()
            .min_w(ui_rem(0.0))
            .flex()
            .flex_col()
            .gap(section_gap)
            .child(wrap(
                SectionHeader::new(view.msg(IntellisenseKey::SettingsSectionSources), ct)
                    .icon(IconName::Sliders),
                render_sources_group(config, view, on_update),
            ))
            .child(wrap(
                SectionHeader::new(view.msg(IntellisenseKey::SettingsSectionRemote), ct)
                    .icon(IconName::Server),
                render_remote_group(config, view, on_update),
            ))
            .into_any_element(),
        SUB_SPECS => wrap(
            SectionHeader::new(view.msg(IntellisenseKey::SettingsSectionExternalSpecs), ct)
                .icon(IconName::Package),
            render_external_specs_section(config, external, view, sink, on_update),
        )
        .into_any_element(),
        SUB_MAINTENANCE => {
            let indexed_label = view.fmt(IntellisenseKey::history_count(history_count));
            wrap(
                SectionHeader::new(view.msg(IntellisenseKey::SettingsSectionMaintenance), ct)
                    .icon(IconName::History)
                    .trailing(indexed_label),
                render_maintenance_actions(history_count, view, sink),
            )
            .into_any_element()
        }
        _ => render_intellisense_settings_tab_v2(
            config,
            history_count,
            external,
            view,
            sink,
            on_update,
        ),
    }
}

/// Live runtime UI state for the External Fig Specs & Community Spec Pack settings section.
pub struct ExternalSpecsUiState<'a> {
    pub report: &'a FigLoadReport,
    pub pack_status: &'a PackDownloadStatus,
    pub open_dir_error: Option<&'a str>,
    pub manifest_url_edit: &'a TextEditState,
    pub manifest_url_focused: bool,
}

/// Renders the IntelliSense settings tab inside Core's Preferences drawer, including toggles for
/// `filter_by_environment`, `enable_live_context`, `show_parameter_hints`, external Fig/withfig
/// JSON specs, and opt-in checksum-verified Community Spec Pack controls.
pub fn render_intellisense_settings_tab_v2(
    config: &IntelliSenseConfigV2,
    history_count: usize,
    external: &ExternalSpecsUiState<'_>,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
    on_update: &SettingsUpdateCallback,
) -> AnyElement {
    let ct = &view.theme.components;
    let m = view.density();
    let indexed_label = view.fmt(IntellisenseKey::history_count(history_count));
    let section_gap = ui_rem(m.scale_custom_gap(14.0, 10.0));
    let group_gap = ui_rem(m.scale_custom_gap(6.0, 4.0));
    let section = |header: SectionHeader, body: AnyElement| {
        div()
            .w_full()
            .min_w(ui_rem(0.0))
            .flex()
            .flex_col()
            .gap(group_gap)
            .child(header)
            .child(body)
    };

    div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .flex_col()
        .gap(section_gap)
        .child(section(
            SectionHeader::new(view.msg(IntellisenseKey::SettingsSectionGeneral), ct)
                .icon(IconName::Lightbulb),
            render_general_group(config, view, on_update),
        ))
        .child(section(
            SectionHeader::new(view.msg(IntellisenseKey::SettingsSectionSources), ct)
                .icon(IconName::Sliders),
            render_sources_group(config, view, on_update),
        ))
        .child(section(
            SectionHeader::new(view.msg(IntellisenseKey::SettingsSectionExternalSpecs), ct)
                .icon(IconName::Package),
            render_external_specs_section(config, external, view, sink, on_update),
        ))
        .child(section(
            SectionHeader::new(view.msg(IntellisenseKey::SettingsSectionRemote), ct)
                .icon(IconName::Server),
            render_remote_group(config, view, on_update),
        ))
        .child(section(
            SectionHeader::new(view.msg(IntellisenseKey::SettingsSectionMaintenance), ct)
                .icon(IconName::History)
                .trailing(indexed_label),
            render_maintenance_actions(history_count, view, sink),
        ))
        .into_any_element()
}

fn save_cfg_cb(
    on_update: &SettingsUpdateCallback,
    updated: IntelliSenseConfigV2,
) -> impl Fn(&mut gpui_kit::Window, &mut gpui_kit::App) + 'static {
    let cb = Rc::clone(on_update);
    move |window: &mut gpui_kit::Window, cx: &mut gpui_kit::App| {
        cb(updated.clone(), window, cx);
    }
}

fn render_general_group(
    config: &IntelliSenseConfigV2,
    view: &WorkspaceRenderView<'_>,
    on_update: &SettingsUpdateCallback,
) -> AnyElement {
    let ct = &view.theme.components;
    let motion = view.effective_motion();
    let child_disabled = !config.enabled;

    let mut cfg_toggle = config.clone();
    cfg_toggle.enabled = !config.enabled;
    let on_toggle_enabled = save_cfg_cb(on_update, cfg_toggle);

    let mut cfg_auto = config.clone();
    cfg_auto.auto_trigger = true;
    let mut cfg_manual = config.clone();
    cfg_manual.auto_trigger = false;
    let trigger_seg = SegmentedControl::new(
        "intellisense-trigger-mode-seg",
        vec![
            SegmentedItem::new(view.msg(IntellisenseKey::SettingsTriggerModeAuto))
                .icon(IconName::Zap)
                .on_select(save_cfg_cb(on_update, cfg_auto)),
            SegmentedItem::new(view.msg(IntellisenseKey::SettingsTriggerModeManual))
                .icon(IconName::Command)
                .on_select(save_cfg_cb(on_update, cfg_manual)),
        ],
        usize::from(!config.auto_trigger),
        ct,
    )
    .size(ControlSize::Sm)
    .disabled(child_disabled)
    .motion(motion);

    let prefix_counts = [1usize, 2, 3];
    let prefix_items: Vec<SegmentedItem> = prefix_counts
        .iter()
        .map(|&count| {
            let mut next = config.clone();
            next.min_prefix_chars = count;
            SegmentedItem::new(count.to_string()).on_select(save_cfg_cb(on_update, next))
        })
        .collect();
    let active_prefix_idx = prefix_counts
        .iter()
        .position(|&c| c == config.min_prefix_chars)
        .unwrap_or(1);
    let min_prefix_seg = SegmentedControl::new(
        "intellisense-min-prefix-seg",
        prefix_items,
        active_prefix_idx,
        ct,
    )
    .size(ControlSize::Sm)
    .compact()
    .disabled(child_disabled || !config.auto_trigger)
    .motion(motion);

    let counts = [5usize, 8, 12, 16];
    let max_items_items: Vec<SegmentedItem> = counts
        .iter()
        .map(|&count| {
            let mut next = config.clone();
            next.max_visible_items = count;
            SegmentedItem::new(count.to_string()).on_select(save_cfg_cb(on_update, next))
        })
        .collect();
    let active_count_idx = counts
        .iter()
        .position(|&c| c == config.max_visible_items)
        .unwrap_or(1);
    let max_items_row = SegmentedControl::new(
        "intellisense-max-items-seg",
        max_items_items,
        active_count_idx,
        ct,
    )
    .size(ControlSize::Sm)
    .compact()
    .disabled(child_disabled)
    .motion(motion);

    let mut cfg_desc = config.clone();
    cfg_desc.show_descriptions = !config.show_descriptions;
    let on_desc = save_cfg_cb(on_update, cfg_desc);

    let mut cfg_param_hints = config.clone();
    cfg_param_hints.show_parameter_hints = !config.show_parameter_hints;
    let on_param_hints = save_cfg_cb(on_update, cfg_param_hints);

    SettingsGroup::new(ct)
        .motion(motion)
        .child(
            ToggleRow::new(
                "intellisense-enable-toggle",
                view.msg(IntellisenseKey::SettingsEnabledLabel),
                config.enabled,
                ct,
            )
            .group_position(GroupRowPosition::First)
            .motion(motion)
            .on_toggle(on_toggle_enabled),
        )
        .child(
            SettingRow::new(
                "intellisense-trigger-mode-row",
                view.msg(IntellisenseKey::SettingsTriggerModeLabel),
                ct,
            )
            .indent(true)
            .stacked(true)
            .disabled(child_disabled)
            .control(trigger_seg)
            .motion(motion),
        )
        .child(
            SettingRow::new(
                "intellisense-min-prefix-row",
                view.msg(IntellisenseKey::SettingsMinPrefixLabel),
                ct,
            )
            .indent(true)
            .disabled(child_disabled || !config.auto_trigger)
            .control(min_prefix_seg)
            .motion(motion),
        )
        .child(
            SettingRow::new(
                "intellisense-max-items-row",
                view.msg(IntellisenseKey::SettingsMaxItemsLabel),
                ct,
            )
            .indent(true)
            .disabled(child_disabled)
            .control(max_items_row)
            .motion(motion),
        )
        .child(
            ToggleRow::new(
                "intellisense-show-desc-toggle",
                view.msg(IntellisenseKey::SettingsShowDescriptionsLabel),
                config.show_descriptions,
                ct,
            )
            .group_position(GroupRowPosition::Middle)
            .indent(true)
            .disabled(child_disabled)
            .motion(motion)
            .on_toggle(on_desc),
        )
        .child(
            ToggleRow::new(
                "intellisense-show-param-hints-toggle",
                view.msg(IntellisenseKey::SettingsShowParamHintsLabel),
                config.show_parameter_hints,
                ct,
            )
            .group_position(GroupRowPosition::Last)
            .indent(true)
            .disabled(child_disabled)
            .motion(motion)
            .on_toggle(on_param_hints),
        )
        .into_any_element()
}

fn render_sources_group(
    config: &IntelliSenseConfigV2,
    view: &WorkspaceRenderView<'_>,
    on_update: &SettingsUpdateCallback,
) -> AnyElement {
    let ct = &view.theme.components;
    let motion = view.effective_motion();
    let child_disabled = !config.enabled;

    let mut cfg_specs = config.clone();
    cfg_specs.enable_specs = !config.enable_specs;
    let mut cfg_env_filter = config.clone();
    cfg_env_filter.filter_by_environment = !config.filter_by_environment;
    let mut cfg_live_ctx = config.clone();
    cfg_live_ctx.enable_live_context = !config.enable_live_context;
    let mut cfg_hist = config.clone();
    cfg_hist.enable_history = !config.enable_history;
    let mut cfg_paths = config.clone();
    cfg_paths.enable_paths = !config.enable_paths;

    SettingsGroup::new(ct)
        .motion(motion)
        .child(
            ToggleRow::new(
                "intellisense-specs-toggle",
                view.msg(IntellisenseKey::SettingsSpecsLabel),
                config.enable_specs,
                ct,
            )
            .group_position(GroupRowPosition::from_index(0, 5))
            .disabled(child_disabled)
            .motion(motion)
            .on_toggle(save_cfg_cb(on_update, cfg_specs)),
        )
        .child(
            ToggleRow::new(
                "intellisense-filter-env-toggle",
                view.msg(IntellisenseKey::SettingsFilterByEnvLabel),
                config.filter_by_environment,
                ct,
            )
            .group_position(GroupRowPosition::from_index(1, 5))
            .disabled(child_disabled)
            .motion(motion)
            .on_toggle(save_cfg_cb(on_update, cfg_env_filter)),
        )
        .child(
            ToggleRow::new(
                "intellisense-live-context-toggle",
                view.msg(IntellisenseKey::SettingsLiveContextLabel),
                config.enable_live_context,
                ct,
            )
            .group_position(GroupRowPosition::from_index(2, 5))
            .subtitle(view.msg(IntellisenseKey::SettingsLiveContextDesc))
            .disabled(child_disabled)
            .motion(motion)
            .on_toggle(save_cfg_cb(on_update, cfg_live_ctx)),
        )
        .child(
            ToggleRow::new(
                "intellisense-history-toggle",
                view.msg(IntellisenseKey::SettingsHistoryLabel),
                config.enable_history,
                ct,
            )
            .group_position(GroupRowPosition::from_index(3, 5))
            .disabled(child_disabled)
            .motion(motion)
            .on_toggle(save_cfg_cb(on_update, cfg_hist)),
        )
        .child(
            ToggleRow::new(
                "intellisense-paths-toggle",
                view.msg(IntellisenseKey::SettingsPathsLabel),
                config.enable_paths,
                ct,
            )
            .group_position(GroupRowPosition::from_index(4, 5))
            .disabled(child_disabled)
            .motion(motion)
            .on_toggle(save_cfg_cb(on_update, cfg_paths)),
        )
        .into_any_element()
}

fn render_remote_group(
    config: &IntelliSenseConfigV2,
    view: &WorkspaceRenderView<'_>,
    on_update: &SettingsUpdateCallback,
) -> AnyElement {
    let ct = &view.theme.components;
    let motion = view.effective_motion();
    let child_disabled = !config.enabled;

    let mut cfg_remote_paths = config.clone();
    cfg_remote_paths.enable_remote_paths = !config.enable_remote_paths;
    let mut cfg_remote_hist = config.clone();
    cfg_remote_hist.enable_remote_history = !config.enable_remote_history;

    let ttl_options = [5u64, 8, 15, 30];
    let ttl_items: Vec<SegmentedItem> = ttl_options
        .iter()
        .map(|&secs| {
            let mut next = config.clone();
            next.remote_path_cache_ttl_secs = secs;
            let label = view.fmt(IntellisenseKey::remote_path_ttl_seconds(secs));
            SegmentedItem::new(label).on_select(save_cfg_cb(on_update, next))
        })
        .collect();
    let active_ttl_idx = ttl_options
        .iter()
        .position(|&s| s == config.remote_path_cache_ttl_secs)
        .unwrap_or(1);
    let remote_ttl_seg =
        SegmentedControl::new("intellisense-remote-ttl-seg", ttl_items, active_ttl_idx, ct)
            .size(ControlSize::Sm)
            .compact()
            .disabled(child_disabled || !config.enable_remote_paths)
            .motion(motion);

    SettingsGroup::new(ct)
        .motion(motion)
        .child(
            ToggleRow::new(
                "intellisense-remote-paths-toggle",
                view.msg(IntellisenseKey::SettingsRemotePathsLabel),
                config.enable_remote_paths,
                ct,
            )
            .group_position(GroupRowPosition::First)
            .disabled(child_disabled)
            .motion(motion)
            .on_toggle(save_cfg_cb(on_update, cfg_remote_paths)),
        )
        .child(
            SettingRow::new(
                "intellisense-remote-ttl-row",
                view.msg(IntellisenseKey::SettingsRemotePathTtlLabel),
                ct,
            )
            .indent(true)
            .disabled(child_disabled || !config.enable_remote_paths)
            .control(remote_ttl_seg)
            .motion(motion),
        )
        .child(
            ToggleRow::new(
                "intellisense-remote-history-toggle",
                view.msg(IntellisenseKey::SettingsRemoteHistoryLabel),
                config.enable_remote_history,
                ct,
            )
            .group_position(GroupRowPosition::Last)
            .subtitle(view.msg(IntellisenseKey::SettingsRemoteHistoryDesc))
            .disabled(child_disabled)
            .motion(motion)
            .on_toggle(save_cfg_cb(on_update, cfg_remote_hist)),
        )
        .into_any_element()
}

fn render_maintenance_actions(
    history_count: usize,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let m = view.density();
    let motion = view.effective_motion();
    let reload_sink = Rc::clone(sink);
    let clear_sink = Rc::clone(sink);

    div()
        .w_full()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(ui_rem(m.input_gap + 2.0))
        .child(
            Button::new(
                "intellisense-reload-history",
                view.msg(IntellisenseKey::SettingsActionReloadHistory),
                ct,
            )
            .variant(ButtonVariant::Subtle)
            .size(ControlSize::Sm)
            .icon(IconName::RefreshCw)
            .motion(motion)
            .on_click(move |window, cx| {
                reload_sink(
                    HostAction::plugin_message(PLUGIN_ID, IntelliSenseMsg::ReloadHistory),
                    window,
                    cx,
                );
            }),
        )
        .child(
            Button::new(
                "intellisense-clear-history",
                view.msg(IntellisenseKey::SettingsActionClearHistory),
                ct,
            )
            .variant(ButtonVariant::DangerOutline)
            .size(ControlSize::Sm)
            .icon(IconName::Trash)
            .disabled(history_count == 0)
            .motion(motion)
            .on_click(move |window, cx| {
                clear_sink(
                    HostAction::plugin_message(PLUGIN_ID, IntelliSenseMsg::ClearHistory),
                    window,
                    cx,
                );
            }),
        )
        .into_any_element()
}

fn render_external_specs_section(
    config: &IntelliSenseConfigV2,
    external: &ExternalSpecsUiState<'_>,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
    on_update: &SettingsUpdateCallback,
) -> AnyElement {
    let ct = &view.theme.components;
    let m = view.density();
    let motion = view.effective_motion();
    let child_disabled = !config.enabled;
    let fig_disabled = child_disabled || !config.enable_specs || !config.enable_fig_specs;
    let report = external.report;
    let is_downloading = external.pack_status.is_in_progress();

    let mut cfg_fig = config.clone();
    cfg_fig.enable_fig_specs = !config.enable_fig_specs;
    let cb_fig = Rc::clone(on_update);
    let on_toggle_fig = move |window: &mut gpui_kit::Window, cx: &mut gpui_kit::App| {
        cb_fig(cfg_fig.clone(), window, cx);
    };

    let status_text = if report.is_loading {
        view.msg(IntellisenseKey::SettingsFigSpecsLoading)
    } else {
        view.fmt(IntellisenseKey::fig_specs_count(
            report.loaded_count,
            report.user_spec_count,
            report.community_spec_count,
        ))
    };

    let mut status_row = div()
        .w_full()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(ui_rem(6.0))
        .child(
            div()
                .min_w_0()
                .text_size(ui_rem(11.5))
                .text_color(ct.text)
                .child(status_text),
        );

    if report.ignored_script_generators > 0 {
        status_row = status_row.child(
            Badge::new(
                view.fmt(IntellisenseKey::fig_specs_scripts_ignored(
                    report.ignored_script_generators,
                )),
                ct,
            )
            .tone(Tone::Warning)
            .size(ControlSize::Xs),
        );
    }

    let reload_specs_sink = Rc::clone(sink);
    let open_dir_sink = Rc::clone(sink);

    let indent_rail = || {
        div()
            .absolute()
            .left(ui_rem(m.row_pad_x))
            .top(ui_rem(8.0))
            .bottom(ui_rem(8.0))
            .w(ui_rem(2.0))
            .rounded_full()
            .bg(ct.border_divider)
    };

    let mut folder_block = div()
        .relative()
        .w_full()
        .min_w(ui_rem(0.0))
        .pl(ui_rem(m.row_indent_pl))
        .pr(ui_rem(m.row_pad_x))
        .py(ui_rem(m.row_pad_y))
        .flex()
        .flex_col()
        .gap(ui_rem(m.row_gap_stacked))
        .child(indent_rail())
        .child(status_row)
        .child(
            div()
                .w_full()
                .min_w_0()
                .overflow_hidden()
                .text_size(ui_rem(10.5))
                .text_color(ct.text_muted)
                .child(report.completions_dir.display().to_string()),
        )
        .child(
            div()
                .w_full()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(ui_rem(6.0))
                .child(
                    Button::new(
                        "intellisense-reload-specs",
                        view.msg(IntellisenseKey::SettingsActionReloadSpecs),
                        ct,
                    )
                    .variant(ButtonVariant::Subtle)
                    .size(ControlSize::Sm)
                    .icon(IconName::RefreshCw)
                    .disabled(fig_disabled || report.is_loading)
                    .motion(motion)
                    .on_click(move |window, cx| {
                        reload_specs_sink(
                            HostAction::plugin_message(PLUGIN_ID, IntelliSenseMsg::ReloadSpecs),
                            window,
                            cx,
                        );
                    }),
                )
                .child(
                    Button::new(
                        "intellisense-open-completions-dir",
                        view.msg(IntellisenseKey::SettingsActionOpenCompletionsDir),
                        ct,
                    )
                    .variant(ButtonVariant::Subtle)
                    .size(ControlSize::Sm)
                    .icon(IconName::FolderOpen)
                    .disabled(child_disabled)
                    .motion(motion)
                    .on_click(move |window, cx| {
                        open_dir_sink(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                IntelliSenseMsg::OpenCompletionsDir,
                            ),
                            window,
                            cx,
                        );
                    }),
                ),
        );

    if let Some(open_err) = external.open_dir_error {
        folder_block = folder_block.child(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_row()
                .items_center()
                .gap(ui_rem(5.0))
                .child(render_icon(IconName::AlertTriangle, 12.0, ct.danger))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .text_size(ui_rem(10.5))
                        .text_color(ct.danger)
                        .child(open_err.to_string()),
                ),
        );
    }

    if report.total_error_count > 0 {
        let mut err_box =
            div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(ui_rem(3.0))
                .px(ui_rem(m.row_pad_x))
                .py(ui_rem(m.row_pad_y))
                .rounded(ui_rem(m.radius_sm))
                .bg(ct.surface)
                .border_1()
                .border_color(ct.warning)
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(ui_rem(5.0))
                        .child(render_icon(IconName::AlertTriangle, 13.0, ct.warning))
                        .child(
                            div()
                                .min_w_0()
                                .text_size(ui_rem(11.0))
                                .text_color(ct.text)
                                .child(view.fmt(IntellisenseKey::fig_specs_errors(
                                    report.total_error_count,
                                ))),
                        ),
                );
        for err in report.errors.iter().take(MAX_INLINE_SPEC_ERRORS) {
            err_box = err_box.child(
                div()
                    .w_full()
                    .min_w_0()
                    .overflow_hidden()
                    .text_size(ui_rem(10.5))
                    .text_color(ct.text_muted)
                    .child(format!("{}: {}", err.file_name, err.message)),
            );
        }
        folder_block = folder_block.child(err_box);
    }

    // Community Spec Pack sub-block (opt-in SHA-256 checksum-verified download / update / remove).
    let mut pack_header_row = div()
        .w_full()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(ui_rem(6.0));

    if let Some(pack) = report.community_pack.as_ref() {
        let short_sha: String = pack.sha256.chars().take(12).collect();
        pack_header_row = pack_header_row.child(
            Badge::new(
                view.fmt(IntellisenseKey::community_pack_installed(
                    pack.version.as_str(),
                    pack.spec_count,
                    short_sha.as_str(),
                )),
                ct,
            )
            .tone(Tone::Success)
            .size(ControlSize::Xs),
        );
    } else {
        pack_header_row = pack_header_row.child(
            Badge::new(
                view.msg(IntellisenseKey::SettingsCommunityPackNotInstalled),
                ct,
            )
            .tone(Tone::Neutral)
            .size(ControlSize::Xs),
        );
    }

    match external.pack_status {
        PackDownloadStatus::Idle | PackDownloadStatus::Completed { .. } => {}
        PackDownloadStatus::FetchingManifest => {
            pack_header_row = pack_header_row.child(
                div()
                    .text_size(ui_rem(11.0))
                    .text_color(ct.text_muted)
                    .child(view.msg(IntellisenseKey::SettingsCommunityPackStatusFetching)),
            );
        }
        PackDownloadStatus::Downloading {
            downloaded_bytes, ..
        } => {
            let kb = downloaded_bytes / 1024;
            pack_header_row = pack_header_row.child(
                div()
                    .text_size(ui_rem(11.0))
                    .text_color(ct.text_muted)
                    .child(view.fmt(IntellisenseKey::community_pack_downloading(kb))),
            );
        }
        PackDownloadStatus::VerifyingChecksum => {
            pack_header_row = pack_header_row.child(
                div()
                    .text_size(ui_rem(11.0))
                    .text_color(ct.text_muted)
                    .child(view.msg(IntellisenseKey::SettingsCommunityPackStatusVerifying)),
            );
        }
        PackDownloadStatus::Extracting => {
            pack_header_row = pack_header_row.child(
                div()
                    .text_size(ui_rem(11.0))
                    .text_color(ct.text_muted)
                    .child(view.msg(IntellisenseKey::SettingsCommunityPackStatusExtracting)),
            );
        }
        PackDownloadStatus::Cancelled => {
            pack_header_row = pack_header_row.child(
                Badge::new(
                    view.msg(IntellisenseKey::SettingsCommunityPackStatusCancelled),
                    ct,
                )
                .tone(Tone::Warning)
                .size(ControlSize::Xs),
            );
        }
        PackDownloadStatus::Failed(msg) => {
            pack_header_row = pack_header_row.child(
                div()
                    .w_full()
                    .min_w_0()
                    .overflow_hidden()
                    .text_size(ui_rem(10.5))
                    .text_color(ct.danger)
                    .child(msg.clone()),
            );
        }
    }

    let focus_sink = Rc::clone(sink);
    let sel_sink = Rc::clone(sink);
    let manifest_input = TextInput::from_state(
        "intellisense-community-manifest-url",
        external.manifest_url_edit,
        ct,
    )
    .placeholder(view.msg(IntellisenseKey::SettingsCommunityPackManifestPlaceholder))
    .focused(external.manifest_url_focused)
    .monospace(true)
    .size(ControlSize::Sm)
    .disabled(fig_disabled || is_downloading)
    .motion(motion)
    .on_focus(move |window, cx| {
        focus_sink(
            HostAction::plugin_message(PLUGIN_ID, IntelliSenseMsg::FocusManifestUrlInput),
            window,
            cx,
        );
    })
    .on_selection_change(move |anchor, cursor, window, cx| {
        sel_sink(
            HostAction::plugin_message(
                PLUGIN_ID,
                IntelliSenseMsg::SetManifestUrlSelection { anchor, cursor },
            ),
            window,
            cx,
        );
    });

    let mut pack_buttons = div()
        .w_full()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(ui_rem(6.0));

    if is_downloading {
        let cancel_sink = Rc::clone(sink);
        pack_buttons = pack_buttons.child(
            Button::new(
                "intellisense-cancel-community-pack",
                view.msg(IntellisenseKey::SettingsCommunityPackActionCancel),
                ct,
            )
            .variant(ButtonVariant::DangerOutline)
            .size(ControlSize::Sm)
            .icon(IconName::Close)
            .motion(motion)
            .on_click(move |window, cx| {
                cancel_sink(
                    HostAction::plugin_message(PLUGIN_ID, IntelliSenseMsg::CancelCommunityPack),
                    window,
                    cx,
                );
            }),
        );
    } else {
        let dl_sink = Rc::clone(sink);
        let dl_label = if report.community_pack.is_some() {
            view.msg(IntellisenseKey::SettingsCommunityPackActionUpdate)
        } else {
            view.msg(IntellisenseKey::SettingsCommunityPackActionDownload)
        };
        pack_buttons = pack_buttons.child(
            Button::new("intellisense-download-community-pack", dl_label, ct)
                .variant(ButtonVariant::Subtle)
                .size(ControlSize::Sm)
                .icon(IconName::Download)
                .disabled(fig_disabled)
                .motion(motion)
                .on_click(move |window, cx| {
                    dl_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            IntelliSenseMsg::DownloadCommunityPack,
                        ),
                        window,
                        cx,
                    );
                }),
        );

        if report.community_pack.is_some() {
            let remove_sink = Rc::clone(sink);
            pack_buttons = pack_buttons.child(
                Button::new(
                    "intellisense-remove-community-pack",
                    view.msg(IntellisenseKey::SettingsCommunityPackActionRemove),
                    ct,
                )
                .variant(ButtonVariant::DangerOutline)
                .size(ControlSize::Sm)
                .icon(IconName::Trash)
                .disabled(fig_disabled)
                .motion(motion)
                .on_click(move |window, cx| {
                    remove_sink(
                        HostAction::plugin_message(PLUGIN_ID, IntelliSenseMsg::RemoveCommunityPack),
                        window,
                        cx,
                    );
                }),
            );
        }
    }

    let pack_block = div()
        .relative()
        .w_full()
        .min_w(ui_rem(0.0))
        .pl(ui_rem(m.row_indent_pl))
        .pr(ui_rem(m.row_pad_x))
        .py(ui_rem(m.row_pad_y))
        .flex()
        .flex_col()
        .gap(ui_rem(m.row_gap_stacked))
        .child(indent_rail())
        .child(pack_header_row)
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(ui_rem(4.0))
                .child(
                    div()
                        .text_size(ui_rem(11.0))
                        .text_color(ct.text_muted)
                        .child(view.msg(IntellisenseKey::SettingsCommunityPackManifestLabel)),
                )
                .child(div().w_full().min_w_0().child(manifest_input)),
        )
        .child(pack_buttons)
        .child(
            div()
                .w_full()
                .flex()
                .flex_row()
                .items_center()
                .gap(ui_rem(5.0))
                .child(render_icon(IconName::ShieldCheck, 12.0, ct.text_muted))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(ui_rem(10.5))
                        .text_color(ct.text_muted)
                        .child(view.msg(IntellisenseKey::SettingsCommunityPackSecurityNote)),
                ),
        );

    SettingsGroup::new(ct)
        .motion(motion)
        .child(
            ToggleRow::new(
                "intellisense-fig-specs-toggle",
                view.msg(IntellisenseKey::SettingsFigSpecsLabel),
                config.enable_fig_specs,
                ct,
            )
            .group_position(GroupRowPosition::First)
            .subtitle(view.msg(IntellisenseKey::SettingsFigSpecsDesc))
            .disabled(child_disabled || !config.enable_specs)
            .motion(motion)
            .on_toggle(on_toggle_fig),
        )
        .child(folder_block)
        .child(pack_block)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn v2_config_defaults_new_toggles_to_true_and_upgrades_legacy_toml_seamlessly() {
        let defaults = IntelliSenseConfigV2::default();
        assert!(defaults.filter_by_environment);
        assert!(defaults.enable_live_context);
        assert!(defaults.show_parameter_hints);
        assert!(defaults.enable_fig_specs);

        // Existing pre-v2 config without the new fields upgrades seamlessly to `true`
        let legacy_toml: toml::Value = toml::from_str(
            r"
            enabled = true
            auto_trigger = false
            max_visible_items = 12
            min_prefix_chars = 3
            show_descriptions = false
            ",
        )
        .expect("valid legacy toml");
        let upgraded = IntelliSenseConfigV2::from_toml(Some(&legacy_toml));
        assert!(upgraded.enabled);
        assert!(!upgraded.auto_trigger);
        assert_eq!(upgraded.max_visible_items, 12);
        assert_eq!(upgraded.min_prefix_chars, 3);
        assert!(!upgraded.show_descriptions);
        assert!(upgraded.filter_by_environment);
        assert!(upgraded.enable_live_context);
        assert!(upgraded.show_parameter_hints);
        assert!(upgraded.enable_fig_specs);
    }

    #[test]
    fn v2_config_roundtrips_explicit_toggle_overrides_and_clamps_bounds() {
        let custom = IntelliSenseConfigV2 {
            max_visible_items: 99,
            min_prefix_chars: 0,
            remote_path_cache_ttl_secs: 999,
            filter_by_environment: false,
            enable_live_context: false,
            show_parameter_hints: false,
            enable_fig_specs: false,
            community_pack_manifest_url: "https://specs.example.com/manifest.json".to_string(),
            ..IntelliSenseConfigV2::default()
        };
        let toml_val = custom.to_toml_value();
        let table = toml_val.as_table().expect("toml table");
        assert_eq!(
            table
                .get(CONFIG_KEY_FILTER_BY_ENVIRONMENT)
                .and_then(toml::Value::as_bool),
            Some(false)
        );
        assert_eq!(
            table
                .get(CONFIG_KEY_ENABLE_LIVE_CONTEXT)
                .and_then(toml::Value::as_bool),
            Some(false)
        );
        assert_eq!(
            table
                .get(CONFIG_KEY_SHOW_PARAMETER_HINTS)
                .and_then(toml::Value::as_bool),
            Some(false)
        );
        assert_eq!(
            table
                .get(CONFIG_KEY_ENABLE_FIG_SPECS)
                .and_then(toml::Value::as_bool),
            Some(false)
        );
        assert_eq!(
            table
                .get(CONFIG_KEY_COMMUNITY_PACK_MANIFEST_URL)
                .and_then(toml::Value::as_str),
            Some("https://specs.example.com/manifest.json")
        );

        let parsed = IntelliSenseConfigV2::from_toml(Some(&toml_val));
        assert_eq!(
            parsed.max_visible_items,
            IntelliSenseConfig::MAX_VISIBLE_ITEMS
        );
        assert_eq!(parsed.min_prefix_chars, 1);
        assert_eq!(
            parsed.remote_path_cache_ttl_secs,
            IntelliSenseConfig::MAX_REMOTE_PATH_CACHE_TTL_SECS
        );
        assert!(!parsed.filter_by_environment);
        assert!(!parsed.enable_live_context);
        assert!(!parsed.show_parameter_hints);
        assert!(!parsed.enable_fig_specs);
        assert_eq!(
            parsed.community_pack_manifest_url,
            "https://specs.example.com/manifest.json"
        );
    }
}
