//! English (`en`) and Simplified Chinese (`zh-CN`) translation bundles for `pawsh.intellisense`.

use pawsh_core::{Locale, TranslationBundle};

/// English translation bundle (`namespace = "intellisense"`).
pub const BUNDLE_EN: TranslationBundle = TranslationBundle::new(
    "intellisense",
    Locale::En,
    &[
        ("plugin.name", "IntelliSense"),
        (
            "plugin.description",
            "VSCode-like cursor-anchored command, flag, history, and path completion popup",
        ),
        ("settings.tab_label", "IntelliSense"),
        ("settings.section.general", "Completion Behavior"),
        ("settings.section.sources", "Suggestion Sources"),
        ("settings.section.remote", "Remote SSH IntelliSense"),
        ("settings.section.maintenance", "History Cache"),
        ("settings.enabled.label", "Enable IntelliSense"),
        (
            "settings.enabled.desc",
            "Show cursor-anchored command, flag, history, and path suggestions while typing",
        ),
        ("settings.trigger_mode.label", "Trigger Mode"),
        (
            "settings.trigger_mode.desc",
            "Automatically open while typing or only when pressing Ctrl+Space",
        ),
        ("settings.trigger_mode.auto", "Auto"),
        ("settings.trigger_mode.manual", "Manual (Ctrl+Space)"),
        ("settings.min_prefix.label", "Min Trigger Characters"),
        (
            "settings.min_prefix.desc",
            "Minimum characters typed on the command word before auto-popup opens",
        ),
        ("settings.max_items.label", "Max Visible Suggestions"),
        (
            "settings.max_items.desc",
            "Maximum number of ranked completions displayed in the popup",
        ),
        ("settings.show_descriptions.label", "Show Descriptions"),
        (
            "settings.show_descriptions.desc",
            "Display inline command, subcommand, and flag descriptions",
        ),
        ("settings.specs.label", "Built-in CLI Command Specs"),
        (
            "settings.specs.desc",
            "Subcommands and flags for git, docker, kubectl, cargo, ssh, systemd, and more",
        ),
        ("settings.history.label", "Shell History Suggestions"),
        (
            "settings.history.desc",
            "Rank frequent and recent commands from bash, zsh, PowerShell, fish, and Pawsh",
        ),
        ("settings.paths.label", "Local Filesystem Paths"),
        (
            "settings.paths.desc",
            "Complete relative and absolute file or directory paths using the active working directory",
        ),
        ("settings.remote_paths.label", "Remote SSH Filesystem Paths"),
        (
            "settings.remote_paths.desc",
            "Complete remote POSIX paths over SFTP using debounced, TTL-cached background listings",
        ),
        ("settings.remote_path_ttl.label", "Remote Path Cache TTL"),
        (
            "settings.remote_path_ttl.desc",
            "Duration cached remote directory listings stay fresh before refreshing over SFTP",
        ),
        ("settings.remote_path_ttl.seconds", "{secs}s"),
        (
            "settings.remote_history.label",
            "Remote Shell History (Opt-in)",
        ),
        (
            "settings.remote_history.desc",
            "Lazily read remote zsh, bash, and fish history over SFTP per SSH session (isolated from local history)",
        ),
        ("settings.history_count", "{count} history entries indexed"),
        ("settings.action.reload_history", "Reload Shell History"),
        ("settings.action.clear_history", "Clear History"),
        ("cmd.trigger.title", "Trigger IntelliSense Suggestions"),
        (
            "cmd.trigger.desc",
            "Open the cursor-anchored completion popup at the active terminal cursor",
        ),
        ("cmd.toggle.title", "Toggle IntelliSense"),
        (
            "cmd.toggle.desc",
            "Enable or disable automatic terminal command IntelliSense",
        ),
        (
            "cmd.reload_history.title",
            "Reload IntelliSense Shell History",
        ),
        (
            "cmd.reload_history.desc",
            "Re-index shell history files from bash, zsh, PowerShell, and fish",
        ),
        ("kind.cmd", "CMD"),
        ("kind.sub", "SUB"),
        ("kind.flag", "FLAG"),
        ("kind.hist", "HIST"),
        ("kind.path", "PATH"),
        ("popup.hint.navigate", "Navigate"),
        ("popup.hint.accept", "Accept"),
        ("popup.hint.dismiss", "Dismiss"),
        ("popup.empty", "No suggestions"),
    ],
);

/// Simplified Chinese translation bundle (`namespace = "intellisense"`).
pub const BUNDLE_ZH_CN: TranslationBundle = TranslationBundle::new(
    "intellisense",
    Locale::ZhCn,
    &[
        ("plugin.name", "智能补全"),
        (
            "plugin.description",
            "类 VSCode 光标跟随终端命令、参数、历史与路径智能补全弹窗",
        ),
        ("settings.tab_label", "智能补全"),
        ("settings.section.general", "补全行为"),
        ("settings.section.sources", "补全数据来源"),
        ("settings.section.remote", "远程 SSH 智能补全"),
        ("settings.section.maintenance", "历史索引缓存"),
        ("settings.enabled.label", "启用智能补全"),
        (
            "settings.enabled.desc",
            "在终端输入时于光标附近显示命令、参数、历史记录与路径补全建议",
        ),
        ("settings.trigger_mode.label", "触发方式"),
        (
            "settings.trigger_mode.desc",
            "选择输入时自动弹出，或仅在按下 Ctrl+Space 时手动触发",
        ),
        ("settings.trigger_mode.auto", "自动触发"),
        ("settings.trigger_mode.manual", "手动触发 (Ctrl+Space)"),
        ("settings.min_prefix.label", "最小触发字符数"),
        (
            "settings.min_prefix.desc",
            "输入命令词时自动弹出补全所需的最小字符数",
        ),
        ("settings.max_items.label", "最大显示条数"),
        (
            "settings.max_items.desc",
            "补全弹窗中一次最多展示的候选建议数量",
        ),
        ("settings.show_descriptions.label", "显示说明文本"),
        (
            "settings.show_descriptions.desc",
            "在候选项右侧展示命令、子命令与参数的简短说明",
        ),
        ("settings.specs.label", "内置 CLI 命令规格库"),
        (
            "settings.specs.desc",
            "提供 git、docker、kubectl、cargo、ssh、systemctl 等常用工具的子命令与参数",
        ),
        ("settings.history.label", "Shell 历史记录补全"),
        (
            "settings.history.desc",
            "综合频率与最近使用时间对 bash、zsh、PowerShell、fish 及 Pawsh 历史命令排序",
        ),
        ("settings.paths.label", "本地文件系统路径补全"),
        (
            "settings.paths.desc",
            "基于当前工作目录自动补全相对路径与绝对路径下的文件和目录",
        ),
        ("settings.remote_paths.label", "远程 SSH 文件系统路径补全"),
        (
            "settings.remote_paths.desc",
            "通过 SFTP 异步防抖与 TTL 缓存目录列表补全远程 POSIX 文件与目录路径",
        ),
        ("settings.remote_path_ttl.label", "远程路径缓存有效期"),
        (
            "settings.remote_path_ttl.desc",
            "远程目录列表在通过 SFTP 重新拉取前保持缓存的时长",
        ),
        ("settings.remote_path_ttl.seconds", "{secs} 秒"),
        (
            "settings.remote_history.label",
            "远程 Shell 历史补全（可选启用）",
        ),
        (
            "settings.remote_history.desc",
            "按 SSH 会话通过 SFTP 惰性只读加载远程 zsh、bash 和 fish 历史命令（与本地历史隔离）",
        ),
        ("settings.history_count", "已索引 {count} 条历史命令"),
        ("settings.action.reload_history", "重新加载 Shell 历史"),
        ("settings.action.clear_history", "清空历史缓存"),
        ("cmd.trigger.title", "触发终端智能补全"),
        (
            "cmd.trigger.desc",
            "在当前终端光标处手动打开命令智能补全弹窗",
        ),
        ("cmd.toggle.title", "开关终端智能补全"),
        ("cmd.toggle.desc", "启用或停用终端输入时的自动智能补全"),
        ("cmd.reload_history.title", "重载智能补全历史索引"),
        (
            "cmd.reload_history.desc",
            "重新解析 bash、zsh、PowerShell 和 fish 的历史记录文件",
        ),
        ("kind.cmd", "命令"),
        ("kind.sub", "子命令"),
        ("kind.flag", "参数"),
        ("kind.hist", "历史"),
        ("kind.path", "路径"),
        ("popup.hint.navigate", "选择"),
        ("popup.hint.accept", "确认"),
        ("popup.hint.dismiss", "关闭"),
        ("popup.empty", "暂无补全建议"),
    ],
);

/// Command Palette English (`en`) command titles & descriptions (`namespace = "cmd"`).
pub const CMD_BUNDLE_EN: TranslationBundle = TranslationBundle::new(
    "cmd",
    Locale::En,
    &[
        (
            "intellisense.trigger.title",
            "Trigger IntelliSense Suggestions",
        ),
        (
            "intellisense.trigger.desc",
            "Open the cursor-anchored completion popup at the active terminal cursor",
        ),
        ("intellisense.toggle.title", "Toggle IntelliSense"),
        (
            "intellisense.toggle.desc",
            "Enable or disable automatic terminal command IntelliSense",
        ),
        (
            "intellisense.reload_history.title",
            "Reload IntelliSense Shell History",
        ),
        (
            "intellisense.reload_history.desc",
            "Re-index shell history files from bash, zsh, PowerShell, and fish",
        ),
    ],
);

/// Command Palette Simplified Chinese (`zh-CN`) command titles & descriptions (`namespace = "cmd"`).
pub const CMD_BUNDLE_ZH_CN: TranslationBundle = TranslationBundle::new(
    "cmd",
    Locale::ZhCn,
    &[
        ("intellisense.trigger.title", "触发终端智能补全"),
        (
            "intellisense.trigger.desc",
            "在当前终端光标处手动打开命令智能补全弹窗",
        ),
        ("intellisense.toggle.title", "开关终端智能补全"),
        (
            "intellisense.toggle.desc",
            "启用或停用终端输入时的自动智能补全",
        ),
        ("intellisense.reload_history.title", "重载智能补全历史索引"),
        (
            "intellisense.reload_history.desc",
            "重新解析 bash、zsh、PowerShell 和 fish 的历史记录文件",
        ),
    ],
);

/// All translation bundles registered by `pawsh.intellisense`.
pub const BUNDLES: &[TranslationBundle] =
    &[BUNDLE_EN, BUNDLE_ZH_CN, CMD_BUNDLE_EN, CMD_BUNDLE_ZH_CN];

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn en_and_zh_cn_bundles_have_exact_key_parity() {
        for (en, zh) in [(BUNDLE_EN, BUNDLE_ZH_CN), (CMD_BUNDLE_EN, CMD_BUNDLE_ZH_CN)] {
            let en_keys: HashSet<&str> = en.entries.iter().map(|(k, _)| *k).collect();
            let zh_keys: HashSet<&str> = zh.entries.iter().map(|(k, _)| *k).collect();

            assert_eq!(en_keys.len(), en.entries.len(), "duplicate EN keys");
            assert_eq!(zh_keys.len(), zh.entries.len(), "duplicate zh-CN keys");
            assert_eq!(en_keys, zh_keys, "EN and zh-CN key sets must match 100%");
            for &(k, v) in en.entries {
                assert!(!k.is_empty() && !v.trim().is_empty());
            }
            for &(k, v) in zh.entries {
                assert!(!k.is_empty() && !v.trim().is_empty());
            }
        }

        // Verify all Remote SSH IntelliSense settings keys are present in both EN and zh-CN
        let en_keys: HashSet<&str> = BUNDLE_EN.entries.iter().map(|(k, _)| *k).collect();
        for required in [
            "settings.section.remote",
            "settings.remote_paths.label",
            "settings.remote_paths.desc",
            "settings.remote_path_ttl.label",
            "settings.remote_path_ttl.desc",
            "settings.remote_path_ttl.seconds",
            "settings.remote_history.label",
            "settings.remote_history.desc",
        ] {
            assert!(
                en_keys.contains(required),
                "missing required i18n key {required}"
            );
        }
    }
}
