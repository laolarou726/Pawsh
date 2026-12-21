//! English (`en`) and Simplified Chinese (`zh-CN`) translation bundles for `pawsh.snippets`.

use pawsh_core::{Locale, TranslationBundle};

/// English (`en`) translation bundle for `pawsh.snippets`.
pub const BUNDLE_EN: TranslationBundle = TranslationBundle::new(
    "snippets",
    Locale::En,
    &[
        ("plugin.name", "Command Snippets"),
        (
            "plugin.description",
            "Hierarchical parameterized command snippets library with fuzzy search, cloud sync, and Insert/Execute/Broadcast actions.",
        ),
        ("sync.label", "Command Snippets"),
        ("drawer.title", "Snippets"),
        ("drawer.subtitle", "{count} snippet(s)"),
        (
            "drawer.search_placeholder",
            "Search snippets, tags, folders…",
        ),
        ("drawer.favorites", "Favorites"),
        ("drawer.all_snippets", "All Snippets"),
        ("drawer.uncategorized", "Uncategorized"),
        ("drawer.folders", "FOLDERS"),
        (
            "drawer.new_folder_placeholder",
            "Folder path (e.g. Docker/Logs)…",
        ),
        ("drawer.rename_folder_placeholder", "New folder path…"),
        ("drawer.empty_title", "No matching snippets"),
        (
            "drawer.empty_desc",
            "Create a reusable command snippet or clear your search filters.",
        ),
        ("drawer.no_session", "No active terminal session"),
        ("drawer.broadcast_count", "{count} target(s)"),
        ("action.new_snippet", "New Snippet"),
        ("action.quick_run", "Quick Run"),
        ("action.new_folder", "New Folder"),
        ("action.rename_folder", "Rename Folder"),
        ("action.delete_folder", "Delete Folder"),
        ("action.insert", "Insert"),
        ("action.execute", "Run"),
        ("action.broadcast", "Broadcast"),
        ("action.edit", "Edit"),
        ("action.delete", "Delete"),
        ("action.favorite", "Toggle Favorite"),
        ("action.save", "Save"),
        ("action.cancel", "Cancel"),
        ("action.close", "Close"),
        ("action.clear", "Clear"),
        ("mode.insert", "Insert"),
        ("mode.execute", "Execute"),
        ("mode.broadcast", "Broadcast"),
        ("tooltip.toggle_drawer", "Toggle Snippets Drawer"),
        (
            "tooltip.insert",
            "Insert command into active terminal (no newline)",
        ),
        (
            "tooltip.execute",
            "Execute command immediately in active terminal",
        ),
        (
            "tooltip.broadcast",
            "Broadcast execute across all open terminals",
        ),
        ("tooltip.quick_run", "Open Quick Run Snippet Picker"),
        ("tooltip.new_snippet", "Create New Snippet"),
        ("tooltip.add_folder", "Create Folder"),
        ("tooltip.rename_folder", "Rename Folder"),
        ("tooltip.delete_folder", "Delete Folder (keeps snippets)"),
        ("tooltip.favorite", "Pin to Favorites"),
        ("tooltip.edit", "Edit Snippet"),
        ("tooltip.delete", "Delete Snippet"),
        ("quick_run.title", "Quick Run Snippet"),
        (
            "quick_run.subtitle",
            "Fuzzy search commands · Enter runs in selected mode · Shift+Enter inserts",
        ),
        ("quick_run.placeholder", "Type to search snippets…"),
        ("quick_run.vars_badge", "{count} var(s)"),
        ("quick_run.empty", "No snippets match your query."),
        ("prompt.title", "Fill Snippet Parameters"),
        (
            "prompt.subtitle",
            "Provide values for interactive template placeholders before dispatching.",
        ),
        ("prompt.preview", "COMMAND PREVIEW"),
        (
            "prompt.remember_defaults",
            "Save values as snippet defaults",
        ),
        ("prompt.placeholder", "Enter value for {name}…"),
        (
            "prompt.hint_keys",
            "Tab: next field · Enter: confirm · Esc: cancel",
        ),
        ("editor.title_new", "New Command Snippet"),
        ("editor.title_edit", "Edit Command Snippet"),
        ("editor.field.title", "Title"),
        ("editor.field.folder", "Folder Path"),
        ("editor.field.tags", "Tags (comma-separated)"),
        ("editor.field.description", "Description"),
        ("editor.field.command", "Command Template"),
        ("editor.field.shell", "Shell Hint"),
        ("editor.field.os", "OS Hint"),
        ("editor.field.favorite", "Favorite"),
        (
            "editor.field.auto_execute",
            "Auto-execute on default launch",
        ),
        (
            "editor.placeholder.title",
            "e.g. Tail Docker Container Logs",
        ),
        ("editor.placeholder.folder", "e.g. Docker/Logs"),
        ("editor.placeholder.tags", "e.g. docker, logs, debug"),
        (
            "editor.placeholder.description",
            "Optional short explanation…",
        ),
        (
            "editor.placeholder.command",
            "e.g. docker logs -f --tail {{lines:100}} {{container|Container|app}}",
        ),
        (
            "editor.vars_help",
            "Built-in vars: {{host}} {{user}} {{cwd}} {{session}} {{date}} {{time}} · Prompted: {{name}}, {{name:default}}, {{name|Prompt|default}}",
        ),
        (
            "editor.err.title_required",
            "Snippet title cannot be empty.",
        ),
        (
            "editor.err.command_required",
            "Command template cannot be empty.",
        ),
        ("shell.any", "Any Shell"),
        ("shell.posix", "POSIX sh"),
        ("shell.bash", "Bash"),
        ("shell.zsh", "Zsh"),
        ("shell.fish", "Fish"),
        ("shell.powershell", "PowerShell"),
        ("shell.cmd", "CMD"),
        ("os.any", "Any OS"),
        ("os.linux", "Linux"),
        ("os.macos", "macOS"),
        ("os.windows", "Windows"),
        ("status.inserted", "Inserted \"{title}\""),
        ("status.executed", "Executed \"{title}\""),
        (
            "status.broadcasted",
            "Broadcasted \"{title}\" to {count} terminal(s)",
        ),
        ("status.no_targets", "No active terminal target available"),
        ("status.folder_created", "Folder \"{path}\" created"),
        ("status.folder_renamed", "Folder renamed to \"{path}\""),
        ("status.folder_deleted", "Folder \"{path}\" removed"),
    ],
);

/// Simplified Chinese (`zh-CN`) translation bundle for `pawsh.snippets`.
pub const BUNDLE_ZH_CN: TranslationBundle = TranslationBundle::new(
    "snippets",
    Locale::ZhCn,
    &[
        ("plugin.name", "命令片段库"),
        (
            "plugin.description",
            "支持分层文件夹、参数模板、模糊搜索、云同步及插入/执行/广播执行的可复用命令片段库。",
        ),
        ("sync.label", "命令片段库"),
        ("drawer.title", "命令片段"),
        ("drawer.subtitle", "{count} 条片段"),
        (
            "drawer.search_placeholder",
            "模糊搜索标题、标签、文件夹或命令…",
        ),
        ("drawer.favorites", "收藏"),
        ("drawer.all_snippets", "全部片段"),
        ("drawer.uncategorized", "未分类"),
        ("drawer.folders", "文件夹"),
        (
            "drawer.new_folder_placeholder",
            "文件夹路径（如 Docker/Logs）…",
        ),
        ("drawer.rename_folder_placeholder", "新的文件夹路径…"),
        ("drawer.empty_title", "未找到匹配的命令片段"),
        (
            "drawer.empty_desc",
            "新建一条可复用命令片段，或清空当前筛选条件。",
        ),
        ("drawer.no_session", "当前没有活跃终端会话"),
        ("drawer.broadcast_count", "{count} 个目标"),
        ("action.new_snippet", "新建片段"),
        ("action.quick_run", "快速运行"),
        ("action.new_folder", "新建文件夹"),
        ("action.rename_folder", "重命名文件夹"),
        ("action.delete_folder", "删除文件夹"),
        ("action.insert", "插入"),
        ("action.execute", "执行"),
        ("action.broadcast", "广播"),
        ("action.edit", "编辑"),
        ("action.delete", "删除"),
        ("action.favorite", "切换收藏"),
        ("action.save", "保存"),
        ("action.cancel", "取消"),
        ("action.close", "关闭"),
        ("action.clear", "清空"),
        ("mode.insert", "插入"),
        ("mode.execute", "执行"),
        ("mode.broadcast", "广播"),
        ("tooltip.toggle_drawer", "切换命令片段抽屉"),
        ("tooltip.insert", "插入到当前终端提示符（不自动回车）"),
        ("tooltip.execute", "立即在当前终端执行该命令"),
        ("tooltip.broadcast", "向所有打开的终端窗格广播执行"),
        ("tooltip.quick_run", "打开快速运行片段选择器"),
        ("tooltip.new_snippet", "创建新命令片段"),
        ("tooltip.add_folder", "新建文件夹"),
        ("tooltip.rename_folder", "重命名文件夹"),
        ("tooltip.delete_folder", "删除文件夹（保留其中片段）"),
        ("tooltip.favorite", "收藏此片段"),
        ("tooltip.edit", "编辑命令片段"),
        ("tooltip.delete", "删除命令片段"),
        ("quick_run.title", "快速运行命令片段"),
        (
            "quick_run.subtitle",
            "模糊搜索片段 · Enter 按所选模式运行 · Shift+Enter 仅插入",
        ),
        ("quick_run.placeholder", "输入关键字搜索命令片段…"),
        ("quick_run.vars_badge", "{count} 个参数"),
        ("quick_run.empty", "没有匹配当前关键字的命令片段。"),
        ("prompt.title", "填写片段参数"),
        (
            "prompt.subtitle",
            "请在发送命令前为交互式模板占位符填写参数值。",
        ),
        ("prompt.preview", "命令预览"),
        ("prompt.remember_defaults", "将当前值保存为该片段的默认参数"),
        ("prompt.placeholder", "输入 {name} 的值…"),
        ("prompt.hint_keys", "Tab 切换字段 · Enter 确认 · Esc 取消"),
        ("editor.title_new", "新建命令片段"),
        ("editor.title_edit", "编辑命令片段"),
        ("editor.field.title", "标题"),
        ("editor.field.folder", "文件夹路径"),
        ("editor.field.tags", "标签（逗号分隔）"),
        ("editor.field.description", "说明"),
        ("editor.field.command", "命令模板"),
        ("editor.field.shell", "Shell 提示"),
        ("editor.field.os", "系统提示"),
        ("editor.field.favorite", "设为收藏"),
        ("editor.field.auto_execute", "默认自动执行"),
        ("editor.placeholder.title", "例如：查看 Docker 容器日志"),
        ("editor.placeholder.folder", "例如：Docker/Logs"),
        ("editor.placeholder.tags", "例如：docker, logs, debug"),
        ("editor.placeholder.description", "可选的简短说明…"),
        (
            "editor.placeholder.command",
            "例如：docker logs -f --tail {{lines:100}} {{container|容器名称|app}}",
        ),
        (
            "editor.vars_help",
            "内置变量：{{host}} {{user}} {{cwd}} {{session}} {{date}} {{time}} · 交互参数：{{name}}、{{name:默认值}}、{{name|提示文本|默认值}}",
        ),
        ("editor.err.title_required", "命令片段标题不能为空。"),
        ("editor.err.command_required", "命令模板不能为空。"),
        ("shell.any", "任意 Shell"),
        ("shell.posix", "POSIX sh"),
        ("shell.bash", "Bash"),
        ("shell.zsh", "Zsh"),
        ("shell.fish", "Fish"),
        ("shell.powershell", "PowerShell"),
        ("shell.cmd", "CMD"),
        ("os.any", "任意系统"),
        ("os.linux", "Linux"),
        ("os.macos", "macOS"),
        ("os.windows", "Windows"),
        ("status.inserted", "已插入 “{title}”"),
        ("status.executed", "已执行 “{title}”"),
        (
            "status.broadcasted",
            "已向 {count} 个终端广播执行 “{title}”",
        ),
        ("status.no_targets", "当前没有可用的终端目标"),
        ("status.folder_created", "已创建文件夹 “{path}”"),
        ("status.folder_renamed", "文件夹已重命名为 “{path}”"),
        ("status.folder_deleted", "已移除文件夹 “{path}”"),
    ],
);

/// English (`en`) command palette localization bundle for `pawsh.snippets`.
pub const CMD_BUNDLE_EN: TranslationBundle = TranslationBundle::new(
    "cmd",
    Locale::En,
    &[
        (
            "pawsh.snippets.toggle_drawer.title",
            "Toggle Snippets Drawer",
        ),
        (
            "pawsh.snippets.toggle_drawer.desc",
            "Show or hide the Command Snippets Library sidebar drawer",
        ),
        ("pawsh.snippets.quick_run.title", "Snippets: Quick Run…"),
        (
            "pawsh.snippets.quick_run.desc",
            "Fuzzy-search and insert, execute, or broadcast a command snippet",
        ),
        (
            "pawsh.snippets.new_snippet.title",
            "Snippets: New Command Snippet…",
        ),
        (
            "pawsh.snippets.new_snippet.desc",
            "Create a new parameterized command snippet in your library",
        ),
    ],
);

/// Simplified Chinese (`zh-CN`) command palette localization bundle for `pawsh.snippets`.
pub const CMD_BUNDLE_ZH_CN: TranslationBundle = TranslationBundle::new(
    "cmd",
    Locale::ZhCn,
    &[
        ("pawsh.snippets.toggle_drawer.title", "切换命令片段抽屉"),
        (
            "pawsh.snippets.toggle_drawer.desc",
            "显示或隐藏命令片段库侧边抽屉",
        ),
        ("pawsh.snippets.quick_run.title", "命令片段：快速运行…"),
        (
            "pawsh.snippets.quick_run.desc",
            "模糊搜索命令片段并执行插入、运行或广播执行",
        ),
        ("pawsh.snippets.new_snippet.title", "命令片段：新建片段…"),
        (
            "pawsh.snippets.new_snippet.desc",
            "在命令片段库中创建一条新的参数化命令片段",
        ),
    ],
);

/// Complete translation bundle slice registered during `SnippetsPlugin::init`.
pub const BUNDLES: &[TranslationBundle] =
    &[BUNDLE_EN, BUNDLE_ZH_CN, CMD_BUNDLE_EN, CMD_BUNDLE_ZH_CN];

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn en_and_zh_cn_bundles_have_exact_key_parity() {
        let pairs = [
            ("snippets", &BUNDLE_EN, &BUNDLE_ZH_CN),
            ("cmd", &CMD_BUNDLE_EN, &CMD_BUNDLE_ZH_CN),
        ];
        for (name, en, zh) in pairs {
            let en_keys: HashSet<&str> = en.entries.iter().map(|(k, _)| *k).collect();
            let zh_keys: HashSet<&str> = zh.entries.iter().map(|(k, _)| *k).collect();
            assert_eq!(
                en_keys.len(),
                en.entries.len(),
                "duplicate keys in {name} EN"
            );
            assert_eq!(
                zh_keys.len(),
                zh.entries.len(),
                "duplicate keys in {name} zh-CN"
            );
            assert_eq!(en_keys, zh_keys, "key mismatch in {name} bundle");
            for (k, v) in en.entries.iter().chain(zh.entries.iter()) {
                assert!(!v.trim().is_empty(), "empty translation for {name}.{k}");
            }
        }
    }
}
