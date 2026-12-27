//! Compile-time checked English (`en`) and Simplified Chinese (`zh-CN`) translation catalog
//! for the Pawsh Out-of-Box Experience (OOBE) first-run setup wizard (`oobe.*` namespace).
//!
//! Shares all 32 built-in plugin display names and descriptions from [`crate::i18n::plugins_meta`]
//! so OOBE Step 3 and Preferences -> Plugins stay 100% consistent with zero duplication.
//! Registered idempotently via [`ensure_oobe_i18n_registered`] (which batches into
//! [`crate::i18n::ensure_app_i18n_registered`]).

use crate::i18n::plugins_meta::PLUGINS_META_OOBE_BUNDLES;
use pawsh_core::TranslationBundle;

/// Owner identifier under which OOBE translation bundles are registered.
pub const OOBE_I18N_OWNER: &str = "pawsh.oobe";

pawsh_core::define_catalog! {
    /// Typed OOBE first-run setup wizard translation keys under namespace `"oobe"`.
    pub catalog OobeKey (namespace = "oobe", catalog = "oobe") {
        // Window & Chrome
        WindowTitle => "window.title",
        HeaderSubtitle => "header.subtitle",
        ActionSkipSetup => "action.skip_setup",
        ActionSkip => "action.skip",
        ActionBack => "action.back",
        ActionNext => "action.next",
        ActionLaunch => "action.launch",
        ActionEdit => "action.edit",

        // 4-step progress stepper
        Step1Short => "step.1.short",
        Step2Short => "step.2.short",
        Step3Short => "step.3.short",
        Step4Short => "step.4.short",
        Step1Title => "step.1.title",
        Step1Subtitle => "step.1.subtitle",
        Step2Title => "step.2.title",
        Step3Title => "step.3.title",
        Step4Title => "step.4.title",

        // Step 1 — Language
        LangFollowSystemTitle => "lang.follow_system.title",
        LangFollowSystemBadge => "lang.follow_system.badge" (fn lang_follow_system_badge(locale)),
        LangEnTitle => "lang.en.title",
        LangEnPreview => "lang.en.preview",
        LangZhTitle => "lang.zh.title",
        LangZhPreview => "lang.zh.preview",
        LangSelectedBadge => "lang.selected_badge",

        // Step 2 — Theme & Colors
        ThemeModeLabel => "theme.mode.label",
        ThemeModeFollowSystem => "theme.mode.follow_system",
        ThemeModeDark => "theme.mode.dark",
        ThemeModeLight => "theme.mode.light",
        ThemePreviewBadgeFollow => "theme.preview_badge.follow" (fn theme_preview_badge_follow(tone)),
        ThemePreviewBadgeFixed => "theme.preview_badge.fixed" (fn theme_preview_badge_fixed(tone)),
        ThemeToneDark => "theme.tone.dark",
        ThemeToneLight => "theme.tone.light",
        ThemePairDarkLabel => "theme.pair.dark_label",
        ThemePairLightLabel => "theme.pair.light_label",
        ThemePairPreviewDark => "theme.pair.preview_dark",
        ThemePairPreviewLight => "theme.pair.preview_light",
        ThemeGridSection => "theme.grid.section",
        ThemeCustomizeSection => "theme.customize.section",
        ThemeAccentLabel => "theme.accent.label",
        ThemeAccentSystem => "theme.accent.system",
        ThemeAccentDefault => "theme.accent.default",
        ThemeAccentSky => "theme.accent.sky",
        ThemeAccentIndigo => "theme.accent.indigo",
        ThemeAccentViolet => "theme.accent.violet",
        ThemeAccentEmerald => "theme.accent.emerald",
        ThemeAccentAmber => "theme.accent.amber",
        ThemeAccentRose => "theme.accent.rose",
        ThemeAccentCyan => "theme.accent.cyan",
        ThemeBgLabel => "theme.bg.label",
        ThemeBgDefault => "theme.bg.default",
        ThemeBgObsidian => "theme.bg.obsidian",
        ThemeBgSlate => "theme.bg.slate",
        ThemeBgCharcoal => "theme.bg.charcoal",
        ThemeBgSnow => "theme.bg.snow",
        ThemeCursorLabel => "theme.cursor.label",
        ThemeCursorDefault => "theme.cursor.default",
        ThemeCursorAccent => "theme.cursor.accent",
        ThemeCursorCyan => "theme.cursor.cyan",
        ThemeCursorMint => "theme.cursor.mint",
        ThemeCursorAmber => "theme.cursor.amber",
        ThemeCursorCoral => "theme.cursor.coral",
        ThemeBlinkLabel => "theme.blink.label",
        ThemeBlinkSolid => "theme.blink.solid",
        ThemeBlinkStepBlink => "theme.blink.step_blink",
        ThemeBlinkSmoothFade => "theme.blink.smooth_fade",
        ThemeBlinkPulse => "theme.blink.pulse",

        // Motion & Low-End PC Performance
        MotionSection => "motion.section",
        MotionHeaderLabel => "motion.header_label" (fn motion_header_label(preset)),
        MotionHeaderTooltip => "motion.header_tooltip",
        MotionPresetUltra => "motion.preset.ultra",
        MotionPresetBalanced => "motion.preset.balanced",
        MotionPresetLowEnd => "motion.preset.low_end",
        MotionPresetMinimal => "motion.preset.minimal",
        MotionPresetOff => "motion.preset.off",
        MotionHintUltra => "motion.hint.ultra",
        MotionHintBalanced => "motion.hint.balanced",
        MotionHintLowEnd => "motion.hint.low_end",
        MotionHintMinimal => "motion.hint.minimal",
        MotionHintOff => "motion.hint.off",
        MotionOsReducedHint => "motion.os_reduced_hint",
        SummaryMotionBadge => "summary.motion.badge" (fn summary_motion_badge(preset)),
        ThemeTerminalPreviewTitle => "theme.terminal_preview.title",
        ThemeTerminalPreviewTab => "theme.terminal_preview.tab",
        ThemeTerminalPreviewStatus => "theme.terminal_preview.status",

        // Step 3 — Plugins
        PluginsPresetRecommended => "plugins.preset.recommended",
        PluginsPresetFullSuite => "plugins.preset.full_suite",
        PluginsPresetMinimal => "plugins.preset.minimal",
        PluginsPresetAllOn => "plugins.preset.all_on",
        PluginsPresetCustom => "plugins.preset.custom",
        PluginsPresetRecommendedDesc => "plugins.preset.recommended.desc",
        PluginsPresetMinimalDesc => "plugins.preset.minimal.desc",
        PluginsPresetFullSuiteDesc => "plugins.preset.full_suite.desc",
        PluginsCustomizeDisclosure => "plugins.customize.disclosure" (fn plugins_customize_disclosure(enabled, total)),
        PluginsSelectedCount => "plugins.selected_count" (fn plugins_selected_count(enabled, total)),
        PluginsCatAppearance => "plugins.cat.appearance",
        PluginsCatProductivity => "plugins.cat.productivity",
        PluginsCatRemoteSsh => "plugins.cat.remote_ssh",
        PluginsCatWorkspace => "plugins.cat.workspace",
        PluginsCatCount => "plugins.cat.count" (fn plugins_cat_count(enabled, total)),
        PluginsCoreOnlyTitle => "plugins.core_only.title",
        PluginsCoreOnlyDesc => "plugins.core_only.desc",
        PluginsBadgeRecommended => "plugins.badge.recommended",
        PluginsBadgeRequires => "plugins.badge.requires" (fn plugins_badge_requires(dep)),

        // Feature tags (all 33 plugins)
        TagThemes => "tag.themes",
        TagAcrylic => "tag.acrylic",
        TagMotion => "tag.motion",
        TagRegex => "tag.regex",
        TagQuickActions => "tag.quick_actions",
        TagShellBlocks => "tag.shell_blocks",
        TagAutocomplete => "tag.autocomplete",
        TagMultiPane => "tag.multi_pane",
        TagSshCore => "tag.ssh_core",
        TagFileTransfer => "tag.file_transfer",
        TagDragDrop => "tag.drag_drop",
        TagPortForward => "tag.port_forward",
        TagSplits => "tag.splits",
        TagStatusBar => "tag.status_bar",
        TagMetrics => "tag.metrics",
        TagProdSafety => "tag.prod_safety",
        TagMinimap => "tag.minimap",
        TagConsoleSearch => "tag.console_search",
        TagNotifications => "tag.notifications",
        TagQuickLaunch => "tag.quick_launch",
        TagHistoryPanel => "tag.history_panel",
        TagTabGroups => "tag.tab_groups",
        TagCloudSync => "tag.cloud_sync",
        TagShortcutsHud => "tag.shortcuts_hud",
        TagSnippets => "tag.snippets",
        TagRunbooks => "tag.runbooks",
        TagTriggers => "tag.triggers",
        TagRecorder => "tag.recorder",
        TagAi => "tag.ai",
        TagSerial => "tag.serial",
        TagTelnet => "tag.telnet",
        TagVnc => "tag.vnc",
        TagRdp => "tag.rdp",
        TagContainers => "tag.containers",
        TagMosh => "tag.mosh",
        TagMux => "tag.mux",
        TagExternalRuntime => "tag.external_runtime",

        // Dependency short names
        DepSsh => "dep.ssh",
        DepStatusBar => "dep.status_bar",
        DepCommandBlocks => "dep.command_blocks",

        // Step 4 — Summary
        SummaryLanguageTitle => "summary.language.title",
        SummaryLanguageFollow => "summary.language.follow" (fn summary_language_follow(locale)),
        SummaryThemeTitle => "summary.theme.title",
        SummaryThemeFollowPair => "summary.theme.follow_pair" (fn summary_theme_follow_pair(dark, light)),
        SummaryThemeFixed => "summary.theme.fixed" (fn summary_theme_fixed(mode, theme)),
        SummaryThemeSystemAccent => "summary.theme.system_accent",
        SummaryThemeCustomAccent => "summary.theme.custom_accent",
        SummaryThemeCustomBg => "summary.theme.custom_bg",
        SummaryThemeCustomCursor => "summary.theme.custom_cursor",
        SummaryPluginsTitle => "summary.plugins.title",
        SummaryPluginsValue => "summary.plugins.value" (fn summary_plugins_value(preset, enabled, total)),
        SummaryPluginsNone => "summary.plugins.none",
        SummaryMotionTitle => "summary.motion.title",
        CloudSyncSectionTitle => "cloud_sync.section.title",
        CloudSyncAutoToggleTitle => "cloud_sync.auto_toggle.title",
        CloudSyncAutoToggleDesc => "cloud_sync.auto_toggle.desc",
        CloudSyncIntervalLabel => "cloud_sync.interval.label",
        CloudSyncIntervalSecs => "cloud_sync.interval.secs" (fn cloud_sync_interval_secs(secs)),
        CloudSyncIntervalMins => "cloud_sync.interval.mins" (fn cloud_sync_interval_mins(mins)),
        SummaryCloudSyncTitle => "summary.cloud_sync.title",
        SummaryCloudSyncOff => "summary.cloud_sync.off",
        SummaryCloudSyncOn => "summary.cloud_sync.on" (fn summary_cloud_sync_on(interval)),
    }
}

/// English (`en`) OOBE UI translation bundle under namespace `"oobe"`.
pub const OOBE_EN: TranslationBundle = OobeKey::BUNDLE_EN;

/// Simplified Chinese (`zh-CN`) OOBE UI translation bundle under namespace `"oobe"`.
pub const OOBE_ZH_CN: TranslationBundle = OobeKey::BUNDLE_ZH_CN;

/// Combined static OOBE translation bundles across all compile-time discovered locales,
/// including all shared built-in plugin metadata entries (`oobe.plugin.<slug>.{name,desc}`).
pub const OOBE_BUNDLES: &[TranslationBundle] =
    pawsh_core::concat_bundles!(OobeKey::BUNDLES, PLUGINS_META_OOBE_BUNDLES);

/// Ensures OOBE (and all `pawsh-app` + A11y) translation bundles are registered once into
/// [`pawsh_core::global_i18n`] via a single atomic batch.
#[inline]
pub fn ensure_oobe_i18n_registered() {
    crate::i18n::ensure_app_i18n_registered();
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::{I18nRegistry, Locale, PluginId};
    use std::collections::BTreeSet;

    #[test]
    fn oobe_catalog_is_valid_and_has_zero_duplicate_keys() {
        pawsh_core::assert_catalog_valid!(OobeKey);
        for locale in Locale::ALL {
            let mut seen = BTreeSet::new();
            for bundle in OOBE_BUNDLES {
                if bundle.resolved_locale() != locale {
                    continue;
                }
                for (full, value) in bundle.collect_entries() {
                    assert!(
                        seen.insert(full.clone()),
                        "duplicate OOBE key `{full}` in {locale:?}"
                    );
                    assert!(!value.trim().is_empty(), "empty value for `{full}`");
                }
            }
        }
    }

    #[test]
    fn oobe_bundles_resolve_in_both_locales() {
        let reg = I18nRegistry::with_core_bundles(Locale::En);
        reg.register_bundles(&PluginId::new(OOBE_I18N_OWNER), OOBE_BUNDLES);

        assert_eq!(reg.t("oobe.window.title"), "Pawsh Setup");
        assert_eq!(reg.t("oobe.action.launch"), "Launch Pawsh");
        assert_eq!(reg.t("oobe.plugin.ssh.name"), "SSH Client");
        assert_eq!(
            reg.t_args(
                "oobe.plugins.selected_count",
                &[("enabled", "10"), ("total", "16")]
            ),
            "10 / 16 enabled"
        );

        reg.set_locale(Locale::ZhCn);
        assert_eq!(reg.t("oobe.window.title"), "Pawsh 初始配置");
        assert_eq!(reg.t("oobe.action.launch"), "启动 Pawsh");
        assert_eq!(reg.t("oobe.plugin.ssh.name"), "SSH 客户端");
        assert_eq!(
            reg.t_args(
                "oobe.plugins.selected_count",
                &[("enabled", "10"), ("total", "16")]
            ),
            "已启用 10 / 16"
        );
    }
}
