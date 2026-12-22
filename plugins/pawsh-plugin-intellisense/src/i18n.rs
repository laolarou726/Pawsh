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
            en: "VSCode-like cursor-anchored command, flag, history, and path completion popup",
            zh_cn: "类 VSCode 光标跟随终端命令、参数、历史与路径智能补全弹窗",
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
            en: "Show Parameter & Signature Hints",
            zh_cn: "显示命令签名与参数提示",
        },
        SettingsShowParamHintsDesc => "settings.show_parameter_hints.desc" {
            en: "Display active command syntax and flag parameter hints in the popup",
            zh_cn: "在弹窗顶部或光标旁显示当前命令语法与参数用法提示",
        },
        SettingsSpecsLabel => "settings.specs.label" {
            en: "Built-in CLI Command Specs",
            zh_cn: "内置 CLI 命令规格库",
        },
        SettingsFilterByEnvLabel => "settings.filter_by_environment.label" {
            en: "Filter by OS, Distro & PATH",
            zh_cn: "按系统环境与 PATH 过滤",
        },
        SettingsFilterByEnvDesc => "settings.filter_by_environment.desc" {
            en: "Only suggest commands compatible with the active OS, Linux distro, shell, and installed binaries",
            zh_cn: "仅建议与当前操作系统、发行版、Shell 及已安装命令兼容的补全项",
        },
        SettingsLiveContextLabel => "settings.enable_live_context.label" {
            en: "Live Context Suggestions",
            zh_cn: "实时上下文智能感知",
        },
        SettingsLiveContextDesc => "settings.enable_live_context.desc" {
            en: "Suggest live folders, Git refs, SSH hosts, Cargo/npm/Make targets, and environment variables",
            zh_cn: "自动感知当前目录、Git 分支标签、SSH 主机、Cargo/npm/Make 目标与环境变量",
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
            en: "Read-only over SFTP, isolated from local history",
            zh_cn: "通过 SFTP 只读加载，与本地历史隔离",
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
            en: "Updating…",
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
            en: "Open the cursor-anchored completion popup at the active terminal cursor",
            zh_cn: "在当前终端光标处手动打开命令智能补全弹窗",
        },
        ToggleTitle => "intellisense.toggle.title" {
            en: "Toggle IntelliSense",
            zh_cn: "开关终端智能补全",
        },
        ToggleDesc => "intellisense.toggle.desc" {
            en: "Enable or disable automatic terminal command IntelliSense",
            zh_cn: "启用或停用终端输入时的自动智能补全",
        },
        ReloadHistoryTitle => "intellisense.reload_history.title" {
            en: "Reload IntelliSense Shell History",
            zh_cn: "重载智能补全历史索引",
        },
        ReloadHistoryDesc => "intellisense.reload_history.desc" {
            en: "Re-index shell history files from bash, zsh, PowerShell, and fish",
            zh_cn: "重新解析 bash、zsh、PowerShell 和 fish 的历史记录文件",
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
        ] {
            let en = key.resolve(Locale::En);
            let zh = key.resolve(Locale::ZhCn);
            assert_ne!(en.trim(), "");
            assert_ne!(zh.trim(), "");
            assert_ne!(en, zh, "expected localized zh-CN copy for {}", key.key());
        }
    }
}
