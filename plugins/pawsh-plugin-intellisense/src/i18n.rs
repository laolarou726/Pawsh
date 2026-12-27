//! English (`en`) and Simplified Chinese (`zh-CN`) typed translation catalogs for `pawsh.intellisense`.

use crate::types::CompletionKind;
use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    /// Compile-time typed translation keys for `pawsh.intellisense` (`namespace = "intellisense"`).
    pub catalog IntellisenseKey (namespace = "intellisense") {
        PluginName => "plugin.name" {
            en: "IntelliSense",
            zh_cn: "智能补全",
        },
        PluginDescription => "plugin.description" {
            en: "Command, flag, history, and path completions",
            zh_cn: "命令、参数、历史与路径补全",
        },
        SettingsTabLabel => "settings.tab_label" {
            en: "IntelliSense",
            zh_cn: "智能补全",
        },
        SettingsSectionGeneral => "settings.section.general" {
            en: "Completion Behavior",
            zh_cn: "补全行为",
        },
        SettingsSectionSources => "settings.section.sources" {
            en: "Suggestion Sources",
            zh_cn: "补全数据来源",
        },
        SettingsSectionExternalSpecs => "settings.section.external_specs" {
            en: "External Specs & Community Pack",
            zh_cn: "外部补全规范与社区扩展包",
        },
        SettingsSectionRemote => "settings.section.remote" {
            en: "Remote SSH IntelliSense",
            zh_cn: "远程 SSH 智能补全",
        },
        SettingsSectionMaintenance => "settings.section.maintenance" {
            en: "History Cache",
            zh_cn: "历史索引缓存",
        },
        SettingsEnabledLabel => "settings.enabled.label" {
            en: "Enable IntelliSense",
            zh_cn: "启用智能补全",
        },
        SettingsTriggerModeLabel => "settings.trigger_mode.label" {
            en: "Trigger Mode",
            zh_cn: "触发方式",
        },
        SettingsTriggerModeAuto => "settings.trigger_mode.auto" {
            en: "Auto",
            zh_cn: "自动触发",
        },
        SettingsTriggerModeManual => "settings.trigger_mode.manual" {
            en: "Manual (Ctrl+Space)",
            zh_cn: "手动触发 (Ctrl+Space)",
        },
        SettingsMinPrefixLabel => "settings.min_prefix.label" {
            en: "Min Trigger Characters",
            zh_cn: "最小触发字符数",
        },
        SettingsMaxItemsLabel => "settings.max_items.label" {
            en: "Max Visible Suggestions",
            zh_cn: "最大显示条数",
        },
        SettingsShowDescriptionsLabel => "settings.show_descriptions.label" {
            en: "Show Descriptions",
            zh_cn: "显示说明文本",
        },
        SettingsShowParamHintsLabel => "settings.show_parameter_hints.label" {
            en: "Show Parameter Hints",
            zh_cn: "显示参数提示",
        },
        SettingsShowParamHintsDesc => "settings.show_parameter_hints.desc" {
            en: "Command syntax and flag hints",
            zh_cn: "显示命令语法与参数提示",
        },
        SettingsSpecsLabel => "settings.specs.label" {
            en: "Built-in CLI Commands",
            zh_cn: "内置 CLI 命令库",
        },
        SettingsFigSpecsLabel => "settings.fig_specs.label" {
            en: "Fig / withfig JSON Specs",
            zh_cn: "启用 Fig / withfig JSON 补全规范",
        },
        SettingsFigSpecsDesc => "settings.fig_specs.desc" {
            en: "Load custom JSON specs from completions/ (built-in Rust specs always take priority)",
            zh_cn: "从 completions/ 加载外部 JSON 规范（内置 Rust 规范始终优先）",
        },
        SettingsFigSpecsCount => "settings.fig_specs.count" (fn fig_specs_count(total, user, community)) {
            en: "{total, plural, one {# external spec loaded} other {# external specs loaded}} ({user} user, {community} community)",
            zh_cn: "已加载 {total} 个外部规范（本地 {user} 个，社区 {community} 个）",
        },
        SettingsFigSpecsLoading => "settings.fig_specs.loading" {
            en: "Scanning completion specs…",
            zh_cn: "正在扫描补全规范…",
        },
        SettingsFigSpecsErrors => "settings.fig_specs.errors" (fn fig_specs_errors(count)) {
            en: "{count, plural, one {# spec file skipped due to errors} other {# spec files skipped due to errors}}",
            zh_cn: "{count} 个规范文件因格式或安全限制已跳过",
        },
        SettingsFigSpecsScriptsIgnored => "settings.fig_specs.scripts_ignored" (fn fig_specs_scripts_ignored(count)) {
            en: "{count, plural, one {# untrusted script generator blocked} other {# untrusted script generators blocked}}",
            zh_cn: "已安全拦截 {count} 个不可信脚本生成器",
        },
        SettingsActionReloadSpecs => "settings.action.reload_specs" {
            en: "Reload Specs",
            zh_cn: "重载规范",
        },
        SettingsActionOpenCompletionsDir => "settings.action.open_completions_dir" {
            en: "Open Completions Folder",
            zh_cn: "打开补全目录",
        },
        SettingsCommunityPackManifestLabel => "settings.community_pack.manifest_label" {
            en: "Community Pack Manifest URL",
            zh_cn: "社区规范包清单地址",
        },
        SettingsCommunityPackManifestPlaceholder => "settings.community_pack.manifest_placeholder" {
            en: "https://…/community-specs-manifest.json",
            zh_cn: "https://…/community-specs-manifest.json",
        },
        SettingsCommunityPackActionDownload => "settings.community_pack.download" {
            en: "Download Community Spec Pack",
            zh_cn: "下载社区补全规范包",
        },
        SettingsCommunityPackActionUpdate => "settings.community_pack.update" {
            en: "Update Community Spec Pack",
            zh_cn: "更新社区补全规范包",
        },
        SettingsCommunityPackActionCancel => "settings.community_pack.cancel" {
            en: "Cancel Download",
            zh_cn: "取消下载",
        },
        SettingsCommunityPackActionRemove => "settings.community_pack.remove" {
            en: "Remove Pack",
            zh_cn: "移除社区包",
        },
        SettingsCommunityPackNotInstalled => "settings.community_pack.not_installed" {
            en: "Not installed",
            zh_cn: "未安装",
        },
        SettingsCommunityPackInstalled => "settings.community_pack.installed" (fn community_pack_installed(version, count, sha)) {
            en: "v{version} • {count} specs • SHA-256 {sha}",
            zh_cn: "v{version} • {count} 个规范 • SHA-256 {sha}",
        },
        SettingsCommunityPackStatusFetching => "settings.community_pack.status.fetching" {
            en: "Fetching pack manifest…",
            zh_cn: "正在获取规范包清单…",
        },
        SettingsCommunityPackStatusDownloading => "settings.community_pack.status.downloading" (fn community_pack_downloading(kb)) {
            en: "Downloading pack ({kb} KiB)…",
            zh_cn: "正在下载规范包（{kb} KiB）…",
        },
        SettingsCommunityPackStatusVerifying => "settings.community_pack.status.verifying" {
            en: "Verifying SHA-256 checksum…",
            zh_cn: "正在校验 SHA-256 摘要…",
        },
        SettingsCommunityPackStatusExtracting => "settings.community_pack.status.extracting" {
            en: "Extracting verified JSON specs…",
            zh_cn: "正在安全解压已校验的 JSON 规范…",
        },
        SettingsCommunityPackStatusCancelled => "settings.community_pack.status.cancelled" {
            en: "Download cancelled",
            zh_cn: "下载已取消",
        },
        SettingsCommunityPackSecurityNote => "settings.community_pack.security_note" {
            en: "SHA-256 verified before extraction; arbitrary shell script generators are never executed",
            zh_cn: "解压前强制校验 SHA-256；绝不执行外部规范中的任意 Shell 脚本",
        },
        SettingsFilterByEnvLabel => "settings.filter_by_environment.label" {
            en: "Filter by OS, Distro & PATH",
            zh_cn: "按系统环境与 PATH 过滤",
        },
        SettingsFilterByEnvDesc => "settings.filter_by_environment.desc" {
            en: "Match active OS, distro, shell, and PATH",
            zh_cn: "仅显示适用于当前系统、Shell 与 PATH 的补全",
        },
        SettingsLiveContextLabel => "settings.enable_live_context.label" {
            en: "Live Context Suggestions",
            zh_cn: "实时上下文补全",
        },
        SettingsLiveContextDesc => "settings.enable_live_context.desc" {
            en: "Git refs, SSH hosts, Cargo/npm/Make targets, env vars",
            zh_cn: "Git 分支、SSH 主机、Cargo/npm/Make 任务与环境变量",
        },
        SettingsHistoryLabel => "settings.history.label" {
            en: "Shell History Suggestions",
            zh_cn: "Shell 历史记录补全",
        },
        SettingsPathsLabel => "settings.paths.label" {
            en: "Local Filesystem Paths",
            zh_cn: "本地文件系统路径补全",
        },
        SettingsRemotePathsLabel => "settings.remote_paths.label" {
            en: "Remote SSH Filesystem Paths",
            zh_cn: "远程 SSH 文件系统路径补全",
        },
        SettingsRemotePathsDesc => "settings.remote_paths.desc" {
            en: "Cached over SFTP",
            zh_cn: "通过 SFTP 缓存",
        },
        SettingsRemotePathTtlLabel => "settings.remote_path_ttl.label" {
            en: "Remote Path Cache TTL",
            zh_cn: "远程路径缓存有效期",
        },
        SettingsRemotePathTtlSeconds => "settings.remote_path_ttl.seconds" (fn remote_path_ttl_seconds(secs)) {
            en: "{secs}s",
            zh_cn: "{secs} 秒",
        },
        SettingsRemoteHistoryLabel => "settings.remote_history.label" {
            en: "Remote Shell History",
            zh_cn: "远程 Shell 历史补全",
        },
        SettingsRemoteHistoryDesc => "settings.remote_history.desc" {
            en: "Read-only, separate from local history",
            zh_cn: "只读，与本地历史隔离",
        },
        SettingsHistoryCount => "settings.history_count" (fn history_count(count)) {
            en: "{count, plural, one {# history entry indexed} other {# history entries indexed}}",
            zh_cn: "已索引 {count} 条历史命令",
        },
        SettingsActionReloadHistory => "settings.action.reload_history" {
            en: "Reload Shell History",
            zh_cn: "重新加载 Shell 历史",
        },
        SettingsActionClearHistory => "settings.action.clear_history" {
            en: "Clear History",
            zh_cn: "清空历史缓存",
        },
        CmdTriggerTitle => "cmd.trigger.title" {
            en: "Trigger IntelliSense Suggestions",
            zh_cn: "触发终端智能补全",
        },
        CmdTriggerDesc => "cmd.trigger.desc" {
            en: "Open the cursor-anchored completion popup at the active terminal cursor",
            zh_cn: "在当前终端光标处手动打开命令智能补全弹窗",
        },
        CmdToggleTitle => "cmd.toggle.title" {
            en: "Toggle IntelliSense",
            zh_cn: "开关终端智能补全",
        },
        CmdToggleDesc => "cmd.toggle.desc" {
            en: "Enable or disable automatic terminal command IntelliSense",
            zh_cn: "启用或停用终端输入时的自动智能补全",
        },
        CmdReloadHistoryTitle => "cmd.reload_history.title" {
            en: "Reload IntelliSense Shell History",
            zh_cn: "重载智能补全历史索引",
        },
        CmdReloadHistoryDesc => "cmd.reload_history.desc" {
            en: "Re-index shell history files from bash, zsh, PowerShell, and fish",
            zh_cn: "重新解析 bash、zsh、PowerShell 和 fish 的历史记录文件",
        },
        KindCmd => "kind.cmd" {
            en: "CMD",
            zh_cn: "命令",
        },
        KindBuiltin => "kind.builtin" {
            en: "SH",
            zh_cn: "内置",
        },
        KindSub => "kind.sub" {
            en: "SUB",
            zh_cn: "子命令",
        },
        KindFlag => "kind.flag" {
            en: "FLAG",
            zh_cn: "参数",
        },
        KindArgValue => "kind.arg_value" {
            en: "VAL",
            zh_cn: "取值",
        },
        KindDir => "kind.dir" {
            en: "DIR",
            zh_cn: "目录",
        },
        KindFile => "kind.file" {
            en: "FILE",
            zh_cn: "文件",
        },
        KindGit => "kind.git" {
            en: "GIT",
            zh_cn: "Git",
        },
        KindTarget => "kind.target" {
            en: "TASK",
            zh_cn: "任务",
        },
        KindHost => "kind.host" {
            en: "HOST",
            zh_cn: "主机",
        },
        KindEnv => "kind.env" {
            en: "ENV",
            zh_cn: "变量",
        },
        KindHist => "kind.hist" {
            en: "HIST",
            zh_cn: "历史",
        },
        KindPath => "kind.path" {
            en: "PATH",
            zh_cn: "路径",
        },
        PopupHintNavigate => "popup.hint.navigate" {
            en: "Navigate",
            zh_cn: "选择",
        },
        PopupHintPrev => "popup.hint.prev" {
            en: "Prev",
            zh_cn: "上一项",
        },
        PopupHintAccept => "popup.hint.accept" {
            en: "Accept",
            zh_cn: "确认",
        },
        PopupHintDismiss => "popup.hint.dismiss" {
            en: "Dismiss",
            zh_cn: "关闭",
        },
        PopupEmpty => "popup.empty" {
            en: "No suggestions",
            zh_cn: "暂无补全建议",
        },
        PopupParamRequired => "popup.param.required" {
            en: "required",
            zh_cn: "必填",
        },
        PopupParamOptional => "popup.param.optional" {
            en: "optional",
            zh_cn: "可选",
        },
        PopupParamHintBadge => "popup.param.hint_badge" {
            en: "PARAM",
            zh_cn: "参数",
        },
        PopupLoading => "popup.loading" {
            en: "Loading…",
            zh_cn: "加载中…",
        },
        PopupUsageLabel => "popup.usage.label" {
            en: "Usage",
            zh_cn: "用法",
        },
    }
}

pawsh_core::define_catalog! {
    /// Command Palette localization catalog for `pawsh.intellisense` (`namespace = "cmd"`).
    pub catalog IntellisenseCmdKey (namespace = "cmd") {
        TriggerTitle => "intellisense.trigger.title" {
            en: "Trigger IntelliSense Suggestions",
            zh_cn: "触发终端智能补全",
        },
        TriggerDesc => "intellisense.trigger.desc" {
            en: "Open completions at the cursor",
            zh_cn: "在光标处打开补全列表",
        },
        ToggleTitle => "intellisense.toggle.title" {
            en: "Toggle IntelliSense",
            zh_cn: "开关终端智能补全",
        },
        ToggleDesc => "intellisense.toggle.desc" {
            en: "Enable or disable terminal completions",
            zh_cn: "启用或停用终端智能补全",
        },
        ReloadHistoryTitle => "intellisense.reload_history.title" {
            en: "Reload IntelliSense Shell History",
            zh_cn: "重载智能补全历史索引",
        },
        ReloadHistoryDesc => "intellisense.reload_history.desc" {
            en: "Re-index shell history files",
            zh_cn: "重新索引 Shell 历史记录",
        },
        ReloadSpecsTitle => "intellisense.reload_specs.title" {
            en: "Reload IntelliSense Completion Specs",
            zh_cn: "重载智能补全外部规范",
        },
        ReloadSpecsDesc => "intellisense.reload_specs.desc" {
            en: "Rescan external Fig/withfig JSON completion specs",
            zh_cn: "重新扫描外部 Fig/withfig JSON 补全规范",
        },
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
    &[BUNDLE_EN, BUNDLE_ZH_CN, CMD_BUNDLE_EN, CMD_BUNDLE_ZH_CN];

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
        assert_eq!(BUNDLE_EN.entries.len(), BUNDLE_ZH_CN.entries.len());
        for (en, zh) in BUNDLE_EN.entries.iter().zip(BUNDLE_ZH_CN.entries.iter()) {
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
