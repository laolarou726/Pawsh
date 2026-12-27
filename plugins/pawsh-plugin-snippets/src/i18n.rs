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
            en: "Reusable command snippets with folders, parameters, and quick run.",
            zh_cn: "支持文件夹、参数模板与快速运行的可复用命令片段。",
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
            en: "Search snippets…",
            zh_cn: "搜索片段…",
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
        ModeHostGroup => "mode.host_group" {
            en: "Host Group",
            zh_cn: "主机组",
        },
        TooltipHostGroup => "tooltip.host_group" {
            en: "Run on an SSH host group…",
            zh_cn: "在 SSH 主机组上批量执行…",
        },
        TooltipImportExport => "tooltip.import_export" {
            en: "Import or export snippets (YAML / JSON)",
            zh_cn: "导入或导出命令片段（YAML / JSON）",
        },
        TooltipGroupSummary => "tooltip.group_summary" {
            en: "View last host-group run summary",
            zh_cn: "查看上次主机组执行结果",
        },
        TooltipToggleDrawer => "tooltip.toggle_drawer" {
            en: "Toggle Snippets Drawer",
            zh_cn: "切换命令片段抽屉",
        },
        TooltipInsert => "tooltip.insert" {
            en: "Insert into active terminal",
            zh_cn: "插入当前终端",
        },
        TooltipExecute => "tooltip.execute" {
            en: "Run in active terminal",
            zh_cn: "在当前终端运行",
        },
        TooltipBroadcast => "tooltip.broadcast" {
            en: "Broadcast to all open terminals",
            zh_cn: "广播到所有终端",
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
            en: "No matching snippets",
            zh_cn: "未找到匹配的片段",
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
            en: "Save as defaults",
            zh_cn: "保存为默认值",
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
            en: "New Snippet",
            zh_cn: "新建片段",
        },
        EditorTitleEdit => "editor.title_edit" {
            en: "Edit Snippet",
            zh_cn: "编辑片段",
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
            en: "Tags",
            zh_cn: "标签",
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
            en: "Auto-execute",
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
            en: "Vars: {{host}} {{user}} {{cwd}} · Params: {{name:def}} · Choices: {{env|choice:dev,prod}}",
            zh_cn: "变量：{{host}} {{user}} {{cwd}} · 参数：{{name:默认}} · 选项：{{env|choice:dev,prod}}",
        },
        PromptChoiceHint => "prompt.choice_hint" {
            en: "Use ←/→ or 1–9 to pick an option · Tab switches field",
            zh_cn: "按 ←/→ 或数字 1–9 选择选项 · Tab 切换字段",
        },
        PromptChoiceDropdown => "prompt.choice_dropdown" (fn prompt_choice_dropdown(count)) {
            en: "{count} options",
            zh_cn: "{count} 个选项",
        },
        IoTitle => "io.title" {
            en: "Import & Export Snippets",
            zh_cn: "导入与导出命令片段",
        },
        IoTabExport => "io.tab_export" {
            en: "Export",
            zh_cn: "导出",
        },
        IoTabImport => "io.tab_import" {
            en: "Import",
            zh_cn: "导入",
        },
        IoFormatLabel => "io.format_label" {
            en: "File Format",
            zh_cn: "文件格式",
        },
        IoScopeLabel => "io.scope_label" {
            en: "Export Scope",
            zh_cn: "导出范围",
        },
        IoScopeAll => "io.scope_all" {
            en: "All Snippets",
            zh_cn: "全部片段",
        },
        IoScopeCurrent => "io.scope_current" {
            en: "Current Filter / Folder",
            zh_cn: "当前筛选 / 文件夹",
        },
        IoExportCount => "io.export_count" (fn io_export_count(count)) {
            en: "{count, plural, one {# snippet ready to export} other {# snippets ready to export}}",
            zh_cn: "将导出 {count} 条命令片段",
        },
        IoActionChooseExport => "io.action_choose_export" {
            en: "Save Export File…",
            zh_cn: "选择导出路径…",
        },
        IoActionChooseImport => "io.action_choose_import" {
            en: "Choose YAML / JSON File…",
            zh_cn: "选择 YAML / JSON 文件…",
        },
        IoImportHint => "io.import_hint" {
            en: "Supports Pawsh YAML (.yaml/.yml) and JSON (.json) files up to 4 MiB.",
            zh_cn: "支持最大 4 MiB 的 Pawsh YAML (.yaml/.yml) 与 JSON (.json) 文件。",
        },
        IoPreviewSummary => "io.preview_summary" (fn io_preview_summary(new_count, conflict_count)) {
            en: "{new_count} new · {conflict_count} conflicts",
            zh_cn: "{new_count} 条新增 · {conflict_count} 条冲突",
        },
        IoConflictModeLabel => "io.conflict_mode_label" {
            en: "On Conflict",
            zh_cn: "冲突处理方式",
        },
        IoConflictSkip => "io.conflict_skip" {
            en: "Skip",
            zh_cn: "跳过",
        },
        IoConflictOverwrite => "io.conflict_overwrite" {
            en: "Overwrite",
            zh_cn: "覆盖",
        },
        IoConflictRename => "io.conflict_rename" {
            en: "Rename",
            zh_cn: "重命名保留",
        },
        IoActionConfirmImport => "io.action_confirm_import" {
            en: "Import Snippets",
            zh_cn: "确认导入",
        },
        StatusExported => "status.exported" (fn status_exported(count, file)) {
            en: "Exported {count} snippet(s) to {file}",
            zh_cn: "已导出 {count} 条片段至 {file}",
        },
        StatusImported => "status.imported" (fn status_imported(added, overwritten, renamed, skipped)) {
            en: "Imported: +{added} new, {overwritten} overwritten, {renamed} renamed, {skipped} skipped",
            zh_cn: "导入完成：新增 {added}，覆盖 {overwritten}，重命名 {renamed}，跳过 {skipped}",
        },
        GroupConfirmTitle => "group.confirm_title" {
            en: "Run Snippet on Host Group",
            zh_cn: "在主机组上批量执行片段",
        },
        GroupSelectLabel => "group.select_label" {
            en: "Target SSH Host Group",
            zh_cn: "目标 SSH 主机组",
        },
        GroupEmptyTitle => "group.empty_title" {
            en: "No saved SSH host groups found. Enable the SSH plugin and add SSH hosts first.",
            zh_cn: "未找到已保存的 SSH 主机组。请先启用 SSH 插件并添加 SSH 主机。",
        },
        GroupTargetsHeader => "group.targets_header" (fn group_targets_header(count)) {
            en: "TARGET HOSTS ({count})",
            zh_cn: "目标主机（{count} 台）",
        },
        GroupSessionLive => "group.session_live" {
            en: "Live session",
            zh_cn: "复用会话",
        },
        GroupSessionConnect => "group.session_connect" {
            en: "Will connect",
            zh_cn: "新建连接",
        },
        GroupConcurrencyLabel => "group.concurrency_label" {
            en: "Max Concurrent Hosts",
            zh_cn: "最大并发主机数",
        },
        GroupTimeoutLabel => "group.timeout_label" {
            en: "Per-Host Timeout",
            zh_cn: "单主机超时",
        },
        GroupRedactLabel => "group.redact_label" {
            en: "Redact secrets in collected output (P1.5)",
            zh_cn: "对收集的输出自动脱敏（P1.5）",
        },
        GroupHazardSafe => "group.hazard_safe" {
            en: "Safe",
            zh_cn: "低风险",
        },
        GroupHazardCaution => "group.hazard_caution" {
            en: "Caution",
            zh_cn: "需注意",
        },
        GroupHazardDangerous => "group.hazard_dangerous" {
            en: "Dangerous",
            zh_cn: "高风险",
        },
        GroupHazardCritical => "group.hazard_critical" {
            en: "Critical",
            zh_cn: "极高风险",
        },
        GroupCheckboxConfirm => "group.checkbox_confirm" {
            en: "I have reviewed every target host and command impact",
            zh_cn: "我已核对所有目标主机与命令影响",
        },
        GroupTypedPrompt => "group.typed_prompt" (fn group_typed_prompt(phrase)) {
            en: "Type {phrase} to confirm execution on protected hosts",
            zh_cn: "输入 {phrase} 以确认在受保护主机上执行",
        },
        GroupActionRun => "group.action_run" (fn group_action_run(count)) {
            en: "Run on {count, plural, one {# Host} other {# Hosts}}",
            zh_cn: "在 {count} 台主机执行",
        },
        GroupSummaryTitle => "group.summary_title" {
            en: "Host-Group Execution Summary",
            zh_cn: "主机组执行结果汇总",
        },
        GroupSearchPlaceholder => "group.search_placeholder" {
            en: "Filter hosts or output…",
            zh_cn: "搜索主机或输出内容…",
        },
        GroupFilterAll => "group.filter_all" {
            en: "All",
            zh_cn: "全部",
        },
        GroupFilterSucceeded => "group.filter_succeeded" {
            en: "Succeeded",
            zh_cn: "成功",
        },
        GroupFilterFailed => "group.filter_failed" {
            en: "Failed",
            zh_cn: "失败",
        },
        GroupFilterRunning => "group.filter_running" {
            en: "Running",
            zh_cn: "执行中",
        },
        GroupActionCancelRun => "group.action_cancel_run" {
            en: "Cancel Run",
            zh_cn: "取消执行",
        },
        GroupActionRetryFailed => "group.action_retry_failed" {
            en: "Retry Failed",
            zh_cn: "重试失败主机",
        },
        GroupActionCopyReport => "group.action_copy_report" {
            en: "Copy Report",
            zh_cn: "复制报告",
        },
        GroupActionExportReport => "group.action_export_report" {
            en: "Export Report…",
            zh_cn: "导出报告…",
        },
        GroupActionExportMd => "group.action_export_md" {
            en: "Export Markdown…",
            zh_cn: "导出 Markdown…",
        },
        GroupActionExportJson => "group.action_export_json" {
            en: "Export JSON…",
            zh_cn: "导出 JSON…",
        },
        GroupStatusPending => "group.status_pending" {
            en: "Pending",
            zh_cn: "等待中",
        },
        GroupStatusRunning => "group.status_running" {
            en: "Running",
            zh_cn: "执行中",
        },
        GroupStatusOk => "group.status_ok" {
            en: "OK",
            zh_cn: "成功",
        },
        GroupStatusFailed => "group.status_failed" {
            en: "Failed",
            zh_cn: "失败",
        },
        GroupStatusTimedOut => "group.status_timed_out" {
            en: "Timed Out",
            zh_cn: "超时",
        },
        GroupStatusCancelled => "group.status_cancelled" {
            en: "Cancelled",
            zh_cn: "已取消",
        },
        GroupExitCode => "group.exit_code" (fn group_exit_code(code)) {
            en: "exit {code}",
            zh_cn: "退出码 {code}",
        },
        GroupStatusSavedReport => "group.status_saved_report" (fn group_status_saved_report(file)) {
            en: "Saved report to {file}",
            zh_cn: "已保存报告至 {file}",
        },
        ErrOpenSaveDialog => "err.open_save_dialog" (fn err_open_save_dialog(err)) {
            en: "Failed to open save dialog: {err}",
            zh_cn: "打开保存对话框失败：{err}",
        },
        ErrOpenFilePicker => "err.open_file_picker" (fn err_open_file_picker(err)) {
            en: "Failed to open file picker: {err}",
            zh_cn: "打开文件选择器失败：{err}",
        },
        GroupRedactedBadge => "group.redacted_badge" (fn group_redacted_badge(count)) {
            en: "{count, plural, one {# secret redacted} other {# secrets redacted}}",
            zh_cn: "已脱敏 {count} 处敏感信息",
        },
        GroupStatusCopied => "group.status_copied" {
            en: "Host-group execution report copied to clipboard",
            zh_cn: "主机组执行报告已复制到剪贴板",
        },
        GroupStatusNoOutput => "group.status_no_output" {
            en: "(no output)",
            zh_cn: "（无输出）",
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
            en: "Any",
            zh_cn: "任意",
        },
        ShellPosix => "shell.posix" {
            en: "sh",
            zh_cn: "sh",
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
            en: "Any",
            zh_cn: "任意",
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
            en: "Broadcast \"{title}\" to {count, plural, one {# terminal} other {# terminals}}",
            zh_cn: "已向 {count} 个终端广播 “{title}”",
        },
        StatusNoTargets => "status.no_targets" {
            en: "No active terminal",
            zh_cn: "无活动终端",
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
            en: "Search and run a snippet",
            zh_cn: "搜索并运行命令片段",
        },
        NewSnippetTitle => "pawsh.snippets.new_snippet.title" {
            en: "Snippets: New Snippet…",
            zh_cn: "命令片段：新建片段…",
        },
        NewSnippetDesc => "pawsh.snippets.new_snippet.desc" {
            en: "Create a new snippet",
            zh_cn: "创建新的命令片段",
        },
        ImportExportTitle => "pawsh.snippets.import_export.title" {
            en: "Snippets: Import / Export (YAML & JSON)…",
            zh_cn: "命令片段：导入 / 导出（YAML 与 JSON）…",
        },
        ImportExportDesc => "pawsh.snippets.import_export.desc" {
            en: "Import or export your command snippets library in YAML or JSON format",
            zh_cn: "以 YAML 或 JSON 格式导入或导出命令片段库",
        },
        RunOnGroupTitle => "pawsh.snippets.run_on_group.title" {
            en: "Snippets: Run on Host Group…",
            zh_cn: "命令片段：在主机组上批量执行…",
        },
        RunOnGroupDesc => "pawsh.snippets.run_on_group.desc" {
            en: "Execute a command snippet across a saved SSH host group with safety confirmation",
            zh_cn: "经安全确认后在已保存的 SSH 主机组上批量执行命令片段",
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
            "Broadcast \"Deploy\" to 1 terminal"
        );
        assert_eq!(
            SnippetsKey::status_broadcasted("Deploy", 3usize).format_static(Locale::En),
            "Broadcast \"Deploy\" to 3 terminals"
        );
        assert_eq!(
            SnippetsKey::status_broadcasted("Deploy", 3usize).format_static(Locale::ZhCn),
            "已向 3 个终端广播 “Deploy”"
        );
    }
}
