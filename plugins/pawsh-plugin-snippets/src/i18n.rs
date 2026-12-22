//! English (`en`) and Simplified Chinese (`zh-CN`) typed translation catalogs for `pawsh.snippets`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    /// Typed translation keys for the `snippets.*` namespace.
    pub catalog SnippetsKey (namespace = "snippets") {
        PluginName => "plugin.name" {
            en: "Command Snippets",
            zh_cn: "命令片段库",
        },
        PluginDescription => "plugin.description" {
            en: "Hierarchical parameterized command snippets library with fuzzy search, cloud sync, and Insert/Execute/Broadcast actions.",
            zh_cn: "支持分层文件夹、参数模板、模糊搜索、云同步及插入/执行/广播执行的可复用命令片段库。",
        },
        SyncLabel => "sync.label" {
            en: "Command Snippets",
            zh_cn: "命令片段库",
        },
        DrawerTitle => "drawer.title" {
            en: "Snippets",
            zh_cn: "命令片段",
        },
        DrawerSubtitle => "drawer.subtitle" (fn drawer_subtitle(count)) {
            en: "{count, plural, one {# snippet} other {# snippets}}",
            zh_cn: "{count} 条片段",
        },
        DrawerSearchPlaceholder => "drawer.search_placeholder" {
            en: "Search snippets, tags, folders…",
            zh_cn: "模糊搜索标题、标签、文件夹或命令…",
        },
        DrawerFavorites => "drawer.favorites" {
            en: "Favorites",
            zh_cn: "收藏",
        },
        DrawerAllSnippets => "drawer.all_snippets" {
            en: "All Snippets",
            zh_cn: "全部片段",
        },
        DrawerUncategorized => "drawer.uncategorized" {
            en: "Uncategorized",
            zh_cn: "未分类",
        },
        DrawerFolders => "drawer.folders" {
            en: "FOLDERS",
            zh_cn: "文件夹",
        },
        DrawerNewFolderPlaceholder => "drawer.new_folder_placeholder" {
            en: "Folder path (e.g. Docker/Logs)…",
            zh_cn: "文件夹路径（如 Docker/Logs）…",
        },
        DrawerRenameFolderPlaceholder => "drawer.rename_folder_placeholder" {
            en: "New folder path…",
            zh_cn: "新的文件夹路径…",
        },
        DrawerEmptyTitle => "drawer.empty_title" {
            en: "No matching snippets",
            zh_cn: "未找到匹配的命令片段",
        },
        DrawerNoSession => "drawer.no_session" {
            en: "No active terminal session",
            zh_cn: "当前没有活跃终端会话",
        },
        DrawerBroadcastCount => "drawer.broadcast_count" (fn drawer_broadcast_count(count)) {
            en: "{count, plural, one {# target} other {# targets}}",
            zh_cn: "{count} 个目标",
        },
        ActionNewSnippet => "action.new_snippet" {
            en: "New Snippet",
            zh_cn: "新建片段",
        },
        ActionQuickRun => "action.quick_run" {
            en: "Quick Run",
            zh_cn: "快速运行",
        },
        ActionNewFolder => "action.new_folder" {
            en: "New Folder",
            zh_cn: "新建文件夹",
        },
        ActionRenameFolder => "action.rename_folder" {
            en: "Rename Folder",
            zh_cn: "重命名文件夹",
        },
        ActionDeleteFolder => "action.delete_folder" {
            en: "Delete Folder",
            zh_cn: "删除文件夹",
        },
        ActionInsert => "action.insert" {
            en: "Insert",
            zh_cn: "插入",
        },
        ActionExecute => "action.execute" {
            en: "Run",
            zh_cn: "执行",
        },
        ActionBroadcast => "action.broadcast" {
            en: "Broadcast",
            zh_cn: "广播",
        },
        ActionEdit => "action.edit" {
            en: "Edit",
            zh_cn: "编辑",
        },
        ActionDelete => "action.delete" {
            en: "Delete",
            zh_cn: "删除",
        },
        ActionFavorite => "action.favorite" {
            en: "Toggle Favorite",
            zh_cn: "切换收藏",
        },
        ActionSave => "action.save" {
            en: "Save",
            zh_cn: "保存",
        },
        ActionCancel => "action.cancel" {
            en: "Cancel",
            zh_cn: "取消",
        },
        ActionClose => "action.close" {
            en: "Close",
            zh_cn: "关闭",
        },
        ActionClear => "action.clear" {
            en: "Clear",
            zh_cn: "清空",
        },
        ModeInsert => "mode.insert" {
            en: "Insert",
            zh_cn: "插入",
        },
        ModeExecute => "mode.execute" {
            en: "Execute",
            zh_cn: "执行",
        },
        ModeBroadcast => "mode.broadcast" {
            en: "Broadcast",
            zh_cn: "广播",
        },
        TooltipToggleDrawer => "tooltip.toggle_drawer" {
            en: "Toggle Snippets Drawer",
            zh_cn: "切换命令片段抽屉",
        },
        TooltipInsert => "tooltip.insert" {
            en: "Insert command into active terminal (no newline)",
            zh_cn: "插入到当前终端提示符（不自动回车）",
        },
        TooltipExecute => "tooltip.execute" {
            en: "Execute command immediately in active terminal",
            zh_cn: "立即在当前终端执行该命令",
        },
        TooltipBroadcast => "tooltip.broadcast" {
            en: "Broadcast execute across all open terminals",
            zh_cn: "向所有打开的终端窗格广播执行",
        },
        TooltipQuickRun => "tooltip.quick_run" {
            en: "Open Quick Run Snippet Picker",
            zh_cn: "打开快速运行片段选择器",
        },
        TooltipNewSnippet => "tooltip.new_snippet" {
            en: "Create New Snippet",
            zh_cn: "创建新命令片段",
        },
        TooltipAddFolder => "tooltip.add_folder" {
            en: "Create Folder",
            zh_cn: "新建文件夹",
        },
        TooltipRenameFolder => "tooltip.rename_folder" {
            en: "Rename Folder",
            zh_cn: "重命名文件夹",
        },
        TooltipDeleteFolder => "tooltip.delete_folder" {
            en: "Delete Folder (keeps snippets)",
            zh_cn: "删除文件夹（保留其中片段）",
        },
        TooltipFavorite => "tooltip.favorite" {
            en: "Pin to Favorites",
            zh_cn: "收藏此片段",
        },
        TooltipEdit => "tooltip.edit" {
            en: "Edit Snippet",
            zh_cn: "编辑命令片段",
        },
        TooltipDelete => "tooltip.delete" {
            en: "Delete Snippet",
            zh_cn: "删除命令片段",
        },
        QuickRunTitle => "quick_run.title" {
            en: "Quick Run Snippet",
            zh_cn: "快速运行命令片段",
        },
        QuickRunSubtitle => "quick_run.subtitle" {
            en: "Enter runs · Shift+Enter inserts",
            zh_cn: "Enter 运行 · Shift+Enter 插入",
        },
        QuickRunPlaceholder => "quick_run.placeholder" {
            en: "Type to search snippets…",
            zh_cn: "输入关键字搜索命令片段…",
        },
        QuickRunVarsBadge => "quick_run.vars_badge" (fn quick_run_vars_badge(count)) {
            en: "{count, plural, one {# var} other {# vars}}",
            zh_cn: "{count} 个参数",
        },
        QuickRunEmpty => "quick_run.empty" {
            en: "No snippets match your query.",
            zh_cn: "没有匹配当前关键字的命令片段。",
        },
        PromptTitle => "prompt.title" {
            en: "Fill Snippet Parameters",
            zh_cn: "填写片段参数",
        },
        PromptPreview => "prompt.preview" {
            en: "COMMAND PREVIEW",
            zh_cn: "命令预览",
        },
        PromptRememberDefaults => "prompt.remember_defaults" {
            en: "Save values as snippet defaults",
            zh_cn: "将当前值保存为该片段的默认参数",
        },
        PromptPlaceholder => "prompt.placeholder" (fn prompt_placeholder(name)) {
            en: "Enter value for {name}…",
            zh_cn: "输入 {name} 的值…",
        },
        PromptHintKeys => "prompt.hint_keys" {
            en: "Tab: next field · Enter: confirm · Esc: cancel",
            zh_cn: "Tab 切换字段 · Enter 确认 · Esc 取消",
        },
        EditorTitleNew => "editor.title_new" {
            en: "New Command Snippet",
            zh_cn: "新建命令片段",
        },
        EditorTitleEdit => "editor.title_edit" {
            en: "Edit Command Snippet",
            zh_cn: "编辑命令片段",
        },
        EditorFieldTitle => "editor.field.title" {
            en: "Title",
            zh_cn: "标题",
        },
        EditorFieldFolder => "editor.field.folder" {
            en: "Folder Path",
            zh_cn: "文件夹路径",
        },
        EditorFieldTags => "editor.field.tags" {
            en: "Tags (comma-separated)",
            zh_cn: "标签（逗号分隔）",
        },
        EditorFieldDescription => "editor.field.description" {
            en: "Description",
            zh_cn: "说明",
        },
        EditorFieldCommand => "editor.field.command" {
            en: "Command Template",
            zh_cn: "命令模板",
        },
        EditorFieldShell => "editor.field.shell" {
            en: "Shell Hint",
            zh_cn: "Shell 提示",
        },
        EditorFieldOs => "editor.field.os" {
            en: "OS Hint",
            zh_cn: "系统提示",
        },
        EditorFieldFavorite => "editor.field.favorite" {
            en: "Favorite",
            zh_cn: "设为收藏",
        },
        EditorFieldAutoExecute => "editor.field.auto_execute" {
            en: "Auto-execute on default launch",
            zh_cn: "默认自动执行",
        },
        EditorPlaceholderTitle => "editor.placeholder.title" {
            en: "e.g. Tail Docker Container Logs",
            zh_cn: "例如：查看 Docker 容器日志",
        },
        EditorPlaceholderFolder => "editor.placeholder.folder" {
            en: "e.g. Docker/Logs",
            zh_cn: "例如：Docker/Logs",
        },
        EditorPlaceholderTags => "editor.placeholder.tags" {
            en: "e.g. docker, logs, debug",
            zh_cn: "例如：docker, logs, debug",
        },
        EditorPlaceholderDescription => "editor.placeholder.description" {
            en: "Optional short explanation…",
            zh_cn: "可选的简短说明…",
        },
        EditorPlaceholderCommand => "editor.placeholder.command" {
            en: "e.g. docker logs -f --tail {{lines:100}} {{container|Container|app}}",
            zh_cn: "例如：docker logs -f --tail {{lines:100}} {{container|容器名称|app}}",
        },
        EditorVarsHelp => "editor.vars_help" {
            en: "Built-in vars: {{host}} {{user}} {{cwd}} {{session}} {{date}} {{time}} · Prompted: {{name}}, {{name:default}}, {{name|Prompt|default}}",
            zh_cn: "内置变量：{{host}} {{user}} {{cwd}} {{session}} {{date}} {{time}} · 交互参数：{{name}}、{{name:默认值}}、{{name|提示文本|默认值}}",
        },
        EditorErrTitleRequired => "editor.err.title_required" {
            en: "Snippet title cannot be empty.",
            zh_cn: "命令片段标题不能为空。",
        },
        EditorErrCommandRequired => "editor.err.command_required" {
            en: "Command template cannot be empty.",
            zh_cn: "命令模板不能为空。",
        },
        ShellAny => "shell.any" {
            en: "Any Shell",
            zh_cn: "任意 Shell",
        },
        ShellPosix => "shell.posix" {
            en: "POSIX sh",
            zh_cn: "POSIX sh",
        },
        ShellBash => "shell.bash" {
            en: "Bash",
            zh_cn: "Bash",
        },
        ShellZsh => "shell.zsh" {
            en: "Zsh",
            zh_cn: "Zsh",
        },
        ShellFish => "shell.fish" {
            en: "Fish",
            zh_cn: "Fish",
        },
        ShellPowerShell => "shell.powershell" {
            en: "PowerShell",
            zh_cn: "PowerShell",
        },
        ShellCmd => "shell.cmd" {
            en: "CMD",
            zh_cn: "CMD",
        },
        OsAny => "os.any" {
            en: "Any OS",
            zh_cn: "任意系统",
        },
        OsLinux => "os.linux" {
            en: "Linux",
            zh_cn: "Linux",
        },
        OsMacOs => "os.macos" {
            en: "macOS",
            zh_cn: "macOS",
        },
        OsWindows => "os.windows" {
            en: "Windows",
            zh_cn: "Windows",
        },
        StatusInserted => "status.inserted" (fn status_inserted(title)) {
            en: "Inserted \"{title}\"",
            zh_cn: "已插入 “{title}”",
        },
        StatusExecuted => "status.executed" (fn status_executed(title)) {
            en: "Executed \"{title}\"",
            zh_cn: "已执行 “{title}”",
        },
        StatusBroadcasted => "status.broadcasted" (fn status_broadcasted(title, count)) {
            en: "Broadcasted \"{title}\" to {count, plural, one {# terminal} other {# terminals}}",
            zh_cn: "已向 {count} 个终端广播执行 “{title}”",
        },
        StatusNoTargets => "status.no_targets" {
            en: "No active terminal target available",
            zh_cn: "当前没有可用的终端目标",
        },
        StatusFolderCreated => "status.folder_created" (fn status_folder_created(path)) {
            en: "Folder \"{path}\" created",
            zh_cn: "已创建文件夹 “{path}”",
        },
        StatusFolderRenamed => "status.folder_renamed" (fn status_folder_renamed(path)) {
            en: "Folder renamed to \"{path}\"",
            zh_cn: "文件夹已重命名为 “{path}”",
        },
        StatusFolderDeleted => "status.folder_deleted" (fn status_folder_deleted(path)) {
            en: "Folder \"{path}\" removed",
            zh_cn: "已移除文件夹 “{path}”",
        },
    }
}

pawsh_core::define_catalog! {
    /// Command palette localization keys for `pawsh.snippets` under the `cmd.*` namespace.
    pub catalog SnippetsCmdKey (namespace = "cmd") {
        ToggleDrawerTitle => "pawsh.snippets.toggle_drawer.title" {
            en: "Toggle Snippets Drawer",
            zh_cn: "切换命令片段抽屉",
        },
        ToggleDrawerDesc => "pawsh.snippets.toggle_drawer.desc" {
            en: "Show or hide the Command Snippets Library sidebar drawer",
            zh_cn: "显示或隐藏命令片段库侧边抽屉",
        },
        QuickRunTitle => "pawsh.snippets.quick_run.title" {
            en: "Snippets: Quick Run…",
            zh_cn: "命令片段：快速运行…",
        },
        QuickRunDesc => "pawsh.snippets.quick_run.desc" {
            en: "Fuzzy-search and insert, execute, or broadcast a command snippet",
            zh_cn: "模糊搜索命令片段并执行插入、运行或广播执行",
        },
        NewSnippetTitle => "pawsh.snippets.new_snippet.title" {
            en: "Snippets: New Command Snippet…",
            zh_cn: "命令片段：新建片段…",
        },
        NewSnippetDesc => "pawsh.snippets.new_snippet.desc" {
            en: "Create a new parameterized command snippet in your library",
            zh_cn: "在命令片段库中创建一条新的参数化命令片段",
        },
    }
}

/// English (`en`) translation bundle for `pawsh.snippets`.
pub const BUNDLE_EN: TranslationBundle = SnippetsKey::BUNDLE_EN;

/// Simplified Chinese (`zh-CN`) translation bundle for `pawsh.snippets`.
pub const BUNDLE_ZH_CN: TranslationBundle = SnippetsKey::BUNDLE_ZH_CN;

/// English (`en`) command palette localization bundle for `pawsh.snippets`.
pub const CMD_BUNDLE_EN: TranslationBundle = SnippetsCmdKey::BUNDLE_EN;

/// Simplified Chinese (`zh-CN`) command palette localization bundle for `pawsh.snippets`.
pub const CMD_BUNDLE_ZH_CN: TranslationBundle = SnippetsCmdKey::BUNDLE_ZH_CN;

/// Complete translation bundle slice registered during `SnippetsPlugin::init`.
pub const BUNDLES: &[TranslationBundle] =
    &[BUNDLE_EN, BUNDLE_ZH_CN, CMD_BUNDLE_EN, CMD_BUNDLE_ZH_CN];

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::Locale;

    #[test]
    fn en_and_zh_cn_bundles_have_exact_key_parity() {
        pawsh_core::assert_catalog_valid!(SnippetsKey);
        pawsh_core::assert_catalog_valid!(SnippetsCmdKey);

        assert_eq!(
            SnippetsKey::drawer_subtitle(1usize).format_static(Locale::En),
            "1 snippet"
        );
        assert_eq!(
            SnippetsKey::drawer_subtitle(4usize).format_static(Locale::En),
            "4 snippets"
        );
        assert_eq!(
            SnippetsKey::drawer_broadcast_count(1usize).format_static(Locale::En),
            "1 target"
        );
        assert_eq!(
            SnippetsKey::drawer_broadcast_count(3usize).format_static(Locale::En),
            "3 targets"
        );
        assert_eq!(
            SnippetsKey::quick_run_vars_badge(1usize).format_static(Locale::En),
            "1 var"
        );
        assert_eq!(
            SnippetsKey::quick_run_vars_badge(2usize).format_static(Locale::En),
            "2 vars"
        );
        assert_eq!(
            SnippetsKey::status_broadcasted("Deploy", 1usize).format_static(Locale::En),
            "Broadcasted \"Deploy\" to 1 terminal"
        );
        assert_eq!(
            SnippetsKey::status_broadcasted("Deploy", 3usize).format_static(Locale::En),
            "Broadcasted \"Deploy\" to 3 terminals"
        );
        assert_eq!(
            SnippetsKey::status_broadcasted("Deploy", 3usize).format_static(Locale::ZhCn),
            "已向 3 个终端广播执行 “Deploy”"
        );
    }
}
