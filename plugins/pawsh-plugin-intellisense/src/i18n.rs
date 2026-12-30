//! English (`en`) and Simplified Chinese (`zh-CN`) typed translation catalogs for `pawsh.intellisense`.

use crate::types::CompletionKind;
use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    /// Compile-time typed translation keys for `pawsh.intellisense` (`namespace = "intellisense"`).
    pub catalog IntellisenseKey (namespace = "intellisense", catalog = "intellisense") {
        PluginName => "plugin.name",
        PluginDescription => "plugin.description",
        SettingsTabLabel => "settings.tab_label",
        SettingsSectionGeneral => "settings.section.general",
        SettingsSectionSources => "settings.section.sources",
        SettingsSectionExternalSpecs => "settings.section.external_specs",
        SettingsSectionRemote => "settings.section.remote",
        SettingsSectionMaintenance => "settings.section.maintenance",
        SettingsSubGeneralTitle => "settings.sub.general.title",
        SettingsSubGeneralDesc => "settings.sub.general.desc",
        SettingsSubSourcesTitle => "settings.sub.sources.title",
        SettingsSubSourcesDesc => "settings.sub.sources.desc",
        SettingsSubSpecsTitle => "settings.sub.specs.title",
        SettingsSubSpecsDesc => "settings.sub.specs.desc",
        SettingsSubMaintenanceTitle => "settings.sub.maintenance.title",
        SettingsSubMaintenanceDesc => "settings.sub.maintenance.desc",
        SettingsOverviewOn => "settings.overview.on",
        SettingsOverviewOff => "settings.overview.off",
        SettingsOverviewSources => "settings.overview.sources" (fn overview_sources(active, total)),
        SettingsOverviewSpecs => "settings.overview.specs" (fn overview_specs(count)),
        SettingsOverviewPack => "settings.overview.pack" (fn overview_pack(version)),
        SettingsEnabledLabel => "settings.enabled.label",
        SettingsTriggerModeLabel => "settings.trigger_mode.label",
        SettingsTriggerModeAuto => "settings.trigger_mode.auto",
        SettingsTriggerModeManual => "settings.trigger_mode.manual",
        SettingsMinPrefixLabel => "settings.min_prefix.label",
        SettingsMaxItemsLabel => "settings.max_items.label",
        SettingsShowDescriptionsLabel => "settings.show_descriptions.label",
        SettingsShowParamHintsLabel => "settings.show_parameter_hints.label",
        SettingsShowParamHintsDesc => "settings.show_parameter_hints.desc",
        SettingsSpecsLabel => "settings.specs.label",
        SettingsFigSpecsLabel => "settings.fig_specs.label",
        SettingsFigSpecsDesc => "settings.fig_specs.desc",
        SettingsFigSpecsCount => "settings.fig_specs.count" (fn fig_specs_count(total, user, community)),
        SettingsFigSpecsLoading => "settings.fig_specs.loading",
        SettingsFigSpecsErrors => "settings.fig_specs.errors" (fn fig_specs_errors(count)),
        SettingsFigSpecsScriptsIgnored => "settings.fig_specs.scripts_ignored" (fn fig_specs_scripts_ignored(count)),
        SettingsActionReloadSpecs => "settings.action.reload_specs",
        SettingsActionOpenCompletionsDir => "settings.action.open_completions_dir",
        SettingsCommunityPackManifestLabel => "settings.community_pack.manifest_label",
        SettingsCommunityPackManifestPlaceholder => "settings.community_pack.manifest_placeholder",
        SettingsCommunityPackActionDownload => "settings.community_pack.download",
        SettingsCommunityPackActionUpdate => "settings.community_pack.update",
        SettingsCommunityPackActionCancel => "settings.community_pack.cancel",
        SettingsCommunityPackActionRemove => "settings.community_pack.remove",
        SettingsCommunityPackNotInstalled => "settings.community_pack.not_installed",
        SettingsCommunityPackInstalled => "settings.community_pack.installed" (fn community_pack_installed(version, count, sha)),
        SettingsCommunityPackStatusFetching => "settings.community_pack.status.fetching",
        SettingsCommunityPackStatusDownloading => "settings.community_pack.status.downloading" (fn community_pack_downloading(kb)),
        SettingsCommunityPackStatusVerifying => "settings.community_pack.status.verifying",
        SettingsCommunityPackStatusExtracting => "settings.community_pack.status.extracting",
        SettingsCommunityPackStatusCancelled => "settings.community_pack.status.cancelled",
        SettingsCommunityPackSecurityNote => "settings.community_pack.security_note",
        SettingsFilterByEnvLabel => "settings.filter_by_environment.label",
        SettingsFilterByEnvDesc => "settings.filter_by_environment.desc",
        SettingsLiveContextLabel => "settings.enable_live_context.label",
        SettingsLiveContextDesc => "settings.enable_live_context.desc",
        SettingsHistoryLabel => "settings.history.label",
        SettingsPathsLabel => "settings.paths.label",
        SettingsRemotePathsLabel => "settings.remote_paths.label",
        SettingsRemotePathsDesc => "settings.remote_paths.desc",
        SettingsRemotePathTtlLabel => "settings.remote_path_ttl.label",
        SettingsRemotePathTtlSeconds => "settings.remote_path_ttl.seconds" (fn remote_path_ttl_seconds(secs)),
        SettingsRemoteHistoryLabel => "settings.remote_history.label",
        SettingsRemoteHistoryDesc => "settings.remote_history.desc",
        SettingsHistoryCount => "settings.history_count" (fn history_count(count)),
        SettingsActionReloadHistory => "settings.action.reload_history",
        SettingsActionClearHistory => "settings.action.clear_history",
        CmdTriggerTitle => "cmd.trigger.title",
        CmdTriggerDesc => "cmd.trigger.desc",
        CmdToggleTitle => "cmd.toggle.title",
        CmdToggleDesc => "cmd.toggle.desc",
        CmdReloadHistoryTitle => "cmd.reload_history.title",
        CmdReloadHistoryDesc => "cmd.reload_history.desc",
        KindCmd => "kind.cmd",
        KindBuiltin => "kind.builtin",
        KindSub => "kind.sub",
        KindFlag => "kind.flag",
        KindArgValue => "kind.arg_value",
        KindDir => "kind.dir",
        KindFile => "kind.file",
        KindGit => "kind.git",
        KindTarget => "kind.target",
        KindHost => "kind.host",
        KindEnv => "kind.env",
        KindHist => "kind.hist",
        KindPath => "kind.path",
        PopupHintNavigate => "popup.hint.navigate",
        PopupHintPrev => "popup.hint.prev",
        PopupHintAccept => "popup.hint.accept",
        PopupHintDismiss => "popup.hint.dismiss",
        PopupEmpty => "popup.empty",
        PopupParamRequired => "popup.param.required",
        PopupParamOptional => "popup.param.optional",
        PopupParamHintBadge => "popup.param.hint_badge",
        PopupLoading => "popup.loading",
        PopupUsageLabel => "popup.usage.label",
    }
}

pawsh_core::define_catalog! {
    /// Command Palette localization catalog for `pawsh.intellisense` (`namespace = "cmd"`).
    pub catalog IntellisenseCmdKey (namespace = "cmd", catalog = "cmd") {
        TriggerTitle => "intellisense.trigger.title",
        TriggerDesc => "intellisense.trigger.desc",
        ToggleTitle => "intellisense.toggle.title",
        ToggleDesc => "intellisense.toggle.desc",
        ReloadHistoryTitle => "intellisense.reload_history.title",
        ReloadHistoryDesc => "intellisense.reload_history.desc",
        ReloadSpecsTitle => "intellisense.reload_specs.title",
        ReloadSpecsDesc => "intellisense.reload_specs.desc",
    }
}

/// Maps every v2 [`CompletionKind`] to its localized compact badge key in [`IntellisenseKey`].
#[inline]
#[must_use]
pub const fn kind_badge_key(kind: CompletionKind) -> IntellisenseKey {
    match kind {
        CompletionKind::Command => IntellisenseKey::KindCmd,
        CompletionKind::Builtin => IntellisenseKey::KindBuiltin,
        CompletionKind::Subcommand => IntellisenseKey::KindSub,
        CompletionKind::Flag => IntellisenseKey::KindFlag,
        CompletionKind::ArgValue => IntellisenseKey::KindArgValue,
        CompletionKind::Directory => IntellisenseKey::KindDir,
        CompletionKind::File => IntellisenseKey::KindFile,
        CompletionKind::GitRef => IntellisenseKey::KindGit,
        CompletionKind::Target => IntellisenseKey::KindTarget,
        CompletionKind::Host => IntellisenseKey::KindHost,
        CompletionKind::EnvVar => IntellisenseKey::KindEnv,
        CompletionKind::History => IntellisenseKey::KindHist,
    }
}

/// English translation bundle (`namespace = "intellisense"`).
pub const BUNDLE_EN: TranslationBundle = IntellisenseKey::BUNDLE_EN;
/// Simplified Chinese translation bundle (`namespace = "intellisense"`).
pub const BUNDLE_ZH_CN: TranslationBundle = IntellisenseKey::BUNDLE_ZH_CN;
/// Command Palette English (`en`) command titles & descriptions (`namespace = "cmd"`).
pub const CMD_BUNDLE_EN: TranslationBundle = IntellisenseCmdKey::BUNDLE_EN;
/// Command Palette Simplified Chinese (`zh-CN`) command titles & descriptions (`namespace = "cmd"`).
pub const CMD_BUNDLE_ZH_CN: TranslationBundle = IntellisenseCmdKey::BUNDLE_ZH_CN;

/// All translation bundles registered by `pawsh.intellisense`.
pub const BUNDLES: &[TranslationBundle] =
    pawsh_core::concat_bundles!(IntellisenseKey::BUNDLES, IntellisenseCmdKey::BUNDLES);

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::Locale;

    #[test]
    fn catalogs_are_valid_and_format_plurals() {
        pawsh_core::assert_catalog_valid!(IntellisenseKey);
        pawsh_core::assert_catalog_valid!(IntellisenseCmdKey);

        assert_eq!(
            IntellisenseKey::history_count(1usize).format_static(Locale::En),
            "1 history entry indexed"
        );
        assert_eq!(
            IntellisenseKey::history_count(42usize).format_static(Locale::En),
            "42 history entries indexed"
        );
        assert_eq!(
            IntellisenseKey::history_count(42usize).format_static(Locale::ZhCn),
            "已索引 42 条历史命令"
        );
    }

    #[test]
    fn en_and_zh_cn_bundles_have_exact_key_parity_and_cover_all_kinds_and_settings() {
        let en_entries = BUNDLE_EN.collect_entries();
        let zh_entries = BUNDLE_ZH_CN.collect_entries();
        assert_eq!(en_entries.len(), zh_entries.len());
        for (en, zh) in en_entries.iter().zip(zh_entries.iter()) {
            assert_eq!(en.0, zh.0, "mismatched key order between EN and zh-CN");
            assert!(!en.1.trim().is_empty(), "empty EN translation for {}", en.0);
            assert!(
                !zh.1.trim().is_empty(),
                "empty zh-CN translation for {}",
                zh.0
            );
        }

        let all_kinds = [
            CompletionKind::Command,
            CompletionKind::Builtin,
            CompletionKind::Subcommand,
            CompletionKind::Flag,
            CompletionKind::ArgValue,
            CompletionKind::Directory,
            CompletionKind::File,
            CompletionKind::GitRef,
            CompletionKind::Target,
            CompletionKind::Host,
            CompletionKind::EnvVar,
            CompletionKind::History,
        ];
        for kind in all_kinds {
            let key = kind_badge_key(kind);
            assert_eq!(
                key.resolve(Locale::En),
                kind.short_label(),
                "EN badge mismatch for {kind:?}"
            );
            assert_ne!(key.resolve(Locale::ZhCn).trim(), "");
        }

        for key in [
            IntellisenseKey::SettingsFilterByEnvLabel,
            IntellisenseKey::SettingsFilterByEnvDesc,
            IntellisenseKey::SettingsLiveContextLabel,
            IntellisenseKey::SettingsLiveContextDesc,
            IntellisenseKey::SettingsShowParamHintsLabel,
            IntellisenseKey::SettingsShowParamHintsDesc,
            IntellisenseKey::PopupParamRequired,
            IntellisenseKey::PopupParamOptional,
            IntellisenseKey::PopupHintPrev,
            IntellisenseKey::PopupLoading,
            IntellisenseKey::SettingsSectionExternalSpecs,
            IntellisenseKey::SettingsFigSpecsLabel,
            IntellisenseKey::SettingsFigSpecsDesc,
            IntellisenseKey::SettingsActionReloadSpecs,
            IntellisenseKey::SettingsActionOpenCompletionsDir,
            IntellisenseKey::SettingsCommunityPackManifestLabel,
            IntellisenseKey::SettingsCommunityPackActionDownload,
            IntellisenseKey::SettingsCommunityPackActionUpdate,
            IntellisenseKey::SettingsCommunityPackActionCancel,
            IntellisenseKey::SettingsCommunityPackActionRemove,
            IntellisenseKey::SettingsCommunityPackNotInstalled,
            IntellisenseKey::SettingsCommunityPackSecurityNote,
        ] {
            let en = key.resolve(Locale::En);
            let zh = key.resolve(Locale::ZhCn);
            assert_ne!(en.trim(), "");
            assert_ne!(zh.trim(), "");
            assert_ne!(en, zh, "expected localized zh-CN copy for {}", key.key());
        }
    }
}
