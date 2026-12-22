//! Preferences -> IntelliSense settings tab renderer (100% localized EN & zh-CN).
//!
//! Renders the v2 IntelliSense settings drawer with environment filtering, live context
//! suggestions, parameter/signature hints, and remote SSH IntelliSense controls.

use crate::engine::IntelliSenseConfig;
use crate::i18n::IntellisenseKey;
use crate::{IntelliSenseMsg, PLUGIN_ID};
use gpui_kit::{AnyElement, IntoElement, ParentElement, Styled, div, px};
use pawsh_plugin_api::HostAction;
use pawsh_ui::components::{
    Button, ButtonVariant, Divider, SectionHeader, SegmentedControl, SegmentedItem, SettingRow,
    SettingsGroup, ToggleRow,
};
use pawsh_ui::{ControlSize, HostActionSink, IconName, WorkspaceRenderView};
use std::rc::Rc;

/// Persisted plugin config key for OS/distro/`$PATH` filtering (defaults to `true`).
pub const CONFIG_KEY_FILTER_BY_ENVIRONMENT: &str = "filter_by_environment";
/// Persisted plugin config key for live dynamic context providers (defaults to `true`).
pub const CONFIG_KEY_ENABLE_LIVE_CONTEXT: &str = "enable_live_context";
/// Persisted plugin config key for command signature and parameter hints (defaults to `true`).
pub const CONFIG_KEY_SHOW_PARAMETER_HINTS: &str = "show_parameter_hints";

/// Unified v2 IntelliSense plugin configuration alias (canonical definition in [`crate::engine::IntelliSenseConfig`]).
pub type IntelliSenseConfigV2 = IntelliSenseConfig;

/// Callback invoked whenever a v2 settings control updates [`IntelliSenseConfigV2`].
pub type SettingsUpdateCallback =
    Rc<dyn Fn(IntelliSenseConfigV2, &mut gpui_kit::Window, &mut gpui_kit::App)>;

/// Renders the upgraded IntelliSense settings tab inside Core's Preferences drawer, including
/// toggles for `filter_by_environment`, `enable_live_context`, and `show_parameter_hints`.
pub fn render_intellisense_settings_tab_v2(
    config: &IntelliSenseConfigV2,
    history_count: usize,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
    on_update: &SettingsUpdateCallback,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();
    let child_disabled = !config.enabled;

    let save_cfg = |updated: IntelliSenseConfigV2| {
        let cb = Rc::clone(on_update);
        move |window: &mut gpui_kit::Window, cx: &mut gpui_kit::App| {
            cb(updated, window, cx);
        }
    };

    // Enable toggle
    let mut cfg_toggle = *config;
    cfg_toggle.enabled = !config.enabled;
    let on_toggle_enabled = save_cfg(cfg_toggle);

    // Trigger mode segmented control
    let mut cfg_auto = *config;
    cfg_auto.auto_trigger = true;
    let mut cfg_manual = *config;
    cfg_manual.auto_trigger = false;
    let trigger_seg = SegmentedControl::new(
        "intellisense-trigger-mode-seg",
        vec![
            SegmentedItem::new(view.msg(IntellisenseKey::SettingsTriggerModeAuto))
                .icon(IconName::Zap)
                .on_select(save_cfg(cfg_auto)),
            SegmentedItem::new(view.msg(IntellisenseKey::SettingsTriggerModeManual))
                .icon(IconName::Command)
                .on_select(save_cfg(cfg_manual)),
        ],
        usize::from(!config.auto_trigger),
        ct,
    )
    .size(ControlSize::Sm)
    .disabled(child_disabled)
    .motion(motion);

    // Min prefix characters segmented control (1 / 2 / 3)
    let prefix_counts = [1usize, 2, 3];
    let prefix_items: Vec<SegmentedItem> = prefix_counts
        .iter()
        .map(|&count| {
            let mut next = *config;
            next.min_prefix_chars = count;
            SegmentedItem::new(count.to_string()).on_select(save_cfg(next))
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

    // Show descriptions & parameter hints toggles
    let mut cfg_desc = *config;
    cfg_desc.show_descriptions = !config.show_descriptions;
    let on_desc = save_cfg(cfg_desc);

    let mut cfg_param_hints = *config;
    cfg_param_hints.show_parameter_hints = !config.show_parameter_hints;
    let on_param_hints = save_cfg(cfg_param_hints);

    // Source & smart awareness toggles
    let mut cfg_specs = *config;
    cfg_specs.enable_specs = !config.enable_specs;
    let on_specs = save_cfg(cfg_specs);

    let mut cfg_env_filter = *config;
    cfg_env_filter.filter_by_environment = !config.filter_by_environment;
    let on_env_filter = save_cfg(cfg_env_filter);

    let mut cfg_live_ctx = *config;
    cfg_live_ctx.enable_live_context = !config.enable_live_context;
    let on_live_ctx = save_cfg(cfg_live_ctx);

    let mut cfg_hist = *config;
    cfg_hist.enable_history = !config.enable_history;
    let on_hist = save_cfg(cfg_hist);

    let mut cfg_paths = *config;
    cfg_paths.enable_paths = !config.enable_paths;
    let on_paths = save_cfg(cfg_paths);

    // Remote SSH IntelliSense toggles & TTL segmented control
    let mut cfg_remote_paths = *config;
    cfg_remote_paths.enable_remote_paths = !config.enable_remote_paths;
    let on_remote_paths = save_cfg(cfg_remote_paths);

    let mut cfg_remote_hist = *config;
    cfg_remote_hist.enable_remote_history = !config.enable_remote_history;
    let on_remote_hist = save_cfg(cfg_remote_hist);

    let ttl_options = [5u64, 8, 15, 30];
    let ttl_items: Vec<SegmentedItem> = ttl_options
        .iter()
        .map(|&secs| {
            let mut next = *config;
            next.remote_path_cache_ttl_secs = secs;
            let label = view.fmt(IntellisenseKey::remote_path_ttl_seconds(secs));
            SegmentedItem::new(label).on_select(save_cfg(next))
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

    // Max visible items segmented control
    let counts = [5usize, 8, 12, 16];
    let max_items_items: Vec<SegmentedItem> = counts
        .iter()
        .map(|&count| {
            let mut next = *config;
            next.max_visible_items = count;
            SegmentedItem::new(count.to_string()).on_select(save_cfg(next))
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

    let reload_sink = Rc::clone(sink);
    let clear_sink = Rc::clone(sink);
    let indexed_label = view.fmt(IntellisenseKey::history_count(history_count));

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(14.0))
        // Section 1: General Behavior
        .child(
            SectionHeader::new(view.msg(IntellisenseKey::SettingsSectionGeneral), ct)
                .icon(IconName::Lightbulb),
        )
        .child(
            SettingsGroup::new(ct)
                .motion(motion)
                .child(
                    ToggleRow::new(
                        "intellisense-enable-toggle",
                        view.msg(IntellisenseKey::SettingsEnabledLabel),
                        config.enabled,
                        ct,
                    )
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
                    .subtitle(view.msg(IntellisenseKey::SettingsShowParamHintsDesc))
                    .indent(true)
                    .disabled(child_disabled)
                    .motion(motion)
                    .on_toggle(on_param_hints),
                ),
        )
        // Section 2: Suggestion Sources & Environment Awareness
        .child(
            SectionHeader::new(view.msg(IntellisenseKey::SettingsSectionSources), ct)
                .icon(IconName::Sliders),
        )
        .child(
            SettingsGroup::new(ct)
                .motion(motion)
                .child(
                    ToggleRow::new(
                        "intellisense-specs-toggle",
                        view.msg(IntellisenseKey::SettingsSpecsLabel),
                        config.enable_specs,
                        ct,
                    )
                    .disabled(child_disabled)
                    .motion(motion)
                    .on_toggle(on_specs),
                )
                .child(
                    ToggleRow::new(
                        "intellisense-filter-env-toggle",
                        view.msg(IntellisenseKey::SettingsFilterByEnvLabel),
                        config.filter_by_environment,
                        ct,
                    )
                    .subtitle(view.msg(IntellisenseKey::SettingsFilterByEnvDesc))
                    .disabled(child_disabled)
                    .motion(motion)
                    .on_toggle(on_env_filter),
                )
                .child(
                    ToggleRow::new(
                        "intellisense-live-context-toggle",
                        view.msg(IntellisenseKey::SettingsLiveContextLabel),
                        config.enable_live_context,
                        ct,
                    )
                    .subtitle(view.msg(IntellisenseKey::SettingsLiveContextDesc))
                    .disabled(child_disabled)
                    .motion(motion)
                    .on_toggle(on_live_ctx),
                )
                .child(
                    ToggleRow::new(
                        "intellisense-history-toggle",
                        view.msg(IntellisenseKey::SettingsHistoryLabel),
                        config.enable_history,
                        ct,
                    )
                    .disabled(child_disabled)
                    .motion(motion)
                    .on_toggle(on_hist),
                )
                .child(
                    ToggleRow::new(
                        "intellisense-paths-toggle",
                        view.msg(IntellisenseKey::SettingsPathsLabel),
                        config.enable_paths,
                        ct,
                    )
                    .disabled(child_disabled)
                    .motion(motion)
                    .on_toggle(on_paths),
                ),
        )
        // Section 3: Remote SSH IntelliSense
        .child(
            SectionHeader::new(view.msg(IntellisenseKey::SettingsSectionRemote), ct)
                .icon(IconName::Server),
        )
        .child(
            SettingsGroup::new(ct)
                .motion(motion)
                .child(
                    ToggleRow::new(
                        "intellisense-remote-paths-toggle",
                        view.msg(IntellisenseKey::SettingsRemotePathsLabel),
                        config.enable_remote_paths,
                        ct,
                    )
                    .subtitle(view.msg(IntellisenseKey::SettingsRemotePathsDesc))
                    .disabled(child_disabled)
                    .motion(motion)
                    .on_toggle(on_remote_paths),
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
                    .subtitle(view.msg(IntellisenseKey::SettingsRemoteHistoryDesc))
                    .disabled(child_disabled)
                    .motion(motion)
                    .on_toggle(on_remote_hist),
                ),
        )
        .child(Divider::horizontal(ct))
        // Section 4: History Maintenance
        .child(
            SectionHeader::new(view.msg(IntellisenseKey::SettingsSectionMaintenance), ct)
                .icon(IconName::History)
                .trailing(indexed_label),
        )
        .child(
            div()
                .w_full()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(8.0))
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
                ),
        )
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

        // Existing pre-v2 config without the 3 new fields upgrades seamlessly to `true`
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
    }
}
