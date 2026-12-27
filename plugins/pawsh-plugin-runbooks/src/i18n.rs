//! English (`en`) and Simplified Chinese (`zh-CN`) typed translation catalogs for `pawsh.runbooks`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    /// Typed translation keys for the `runbooks.*` namespace.
    pub catalog RunbooksKey (namespace = "runbooks") {
        PluginName => "plugin.name" {
            en: "Workflows & Runbooks",
            zh_cn: "工作流与操作手册",
        },
        PluginDescription => "plugin.description" {
            en: "Interactive Markdown runbooks with parameterized guarded step execution and Warp workflow YAML import.",
            zh_cn: "支持参数化受保护分步执行与 Warp 工作流 YAML 导入的交互式 Markdown 操作手册。",
        },
        SyncLabel => "sync.label" {
            en: "Runbooks & Workflows",
            zh_cn: "操作手册与工作流",
        },
        DrawerTitle => "drawer.title" {
            en: "Runbooks",
            zh_cn: "操作手册",
        },
        DrawerSearchPlaceholder => "drawer.search_placeholder" {
            en: "Search runbooks, tags, or commands…",
            zh_cn: "搜索手册、标签或命令…",
        },
        DrawerAllTags => "drawer.all_tags" {
            en: "All",
            zh_cn: "全部",
        },
        DrawerLibrarySection => "drawer.library_section" {
            en: "LIBRARY",
            zh_cn: "手册库",
        },
        DrawerParamsSection => "drawer.params_section" {
            en: "PARAMETERS",
            zh_cn: "运行参数",
        },
        DrawerStepsSection => "drawer.steps_section" {
            en: "STEPS",
            zh_cn: "执行步骤",
        },
        DrawerEmptyTitle => "drawer.empty_title" {
            en: "No matching runbooks",
            zh_cn: "未找到匹配的操作手册",
        },
        DrawerSelectHint => "drawer.select_hint" {
            en: "Select a runbook to view parameters and run steps.",
            zh_cn: "选择一份操作手册以填写参数并分步执行。",
        },
        DrawerConflictLabel => "drawer.conflict_label" {
            en: "Import conflict",
            zh_cn: "导入冲突策略",
        },
        ConflictRename => "conflict.rename" {
            en: "Rename",
            zh_cn: "重命名保留",
        },
        ConflictSkip => "conflict.skip" {
            en: "Skip",
            zh_cn: "跳过冲突",
        },
        ConflictOverwrite => "conflict.overwrite" {
            en: "Overwrite",
            zh_cn: "覆盖现有",
        },
        ActionNew => "action.new" {
            en: "New",
            zh_cn: "新建",
        },
        ActionEdit => "action.edit" {
            en: "Edit",
            zh_cn: "编辑",
        },
        ActionDelete => "action.delete" {
            en: "Delete",
            zh_cn: "删除",
        },
        ActionImportMd => "action.import_md" {
            en: "Import .md",
            zh_cn: "导入 .md",
        },
        ActionImportWarp => "action.import_warp" {
            en: "Import Warp",
            zh_cn: "导入 Warp",
        },
        ActionExportMd => "action.export_md" {
            en: "Export .md",
            zh_cn: "导出 .md",
        },
        ActionResetParams => "action.reset_params" {
            en: "Reset",
            zh_cn: "重置",
        },
        ActionClear => "action.clear" {
            en: "Clear",
            zh_cn: "清空",
        },
        ActionCopy => "action.copy" {
            en: "Copy",
            zh_cn: "复制",
        },
        ActionInsert => "action.insert" {
            en: "Insert",
            zh_cn: "插入",
        },
        ActionRun => "action.run" {
            en: "Run",
            zh_cn: "运行",
        },
        ActionAddStep => "action.add_step" {
            en: "Add Step",
            zh_cn: "添加步骤",
        },
        TooltipToggleDrawer => "tooltip.toggle_drawer" {
            en: "Toggle Runbooks Drawer",
            zh_cn: "切换操作手册抽屉",
        },
        TooltipNewRunbook => "tooltip.new_runbook" {
            en: "Create new runbook",
            zh_cn: "新建操作手册",
        },
        TooltipImportMd => "tooltip.import_md" {
            en: "Import native Markdown (.md) runbook",
            zh_cn: "导入原生 Markdown (.md) 操作手册",
        },
        TooltipImportWarp => "tooltip.import_warp" {
            en: "Import Warp workflow (.yaml / .yml)",
            zh_cn: "导入 Warp 工作流 (.yaml / .yml)",
        },
        TooltipExportMd => "tooltip.export_md" {
            en: "Export active runbook as Markdown (.md)",
            zh_cn: "将当前手册导出为 Markdown (.md)",
        },
        TooltipEditRunbook => "tooltip.edit_runbook" {
            en: "Edit runbook",
            zh_cn: "编辑操作手册",
        },
        TooltipDeleteRunbook => "tooltip.delete_runbook" {
            en: "Delete runbook",
            zh_cn: "删除操作手册",
        },
        TooltipRunGuarded => "tooltip.run_guarded" {
            en: "Execute step via environment command guard",
            zh_cn: "通过环境安全守卫执行此步骤",
        },
        TooltipInsertPrompt => "tooltip.insert_prompt" {
            en: "Insert rendered command into terminal prompt without executing",
            zh_cn: "将渲染后的命令插入终端提示符但不立即执行",
        },
        TooltipCopyStep => "tooltip.copy_step" {
            en: "Copy rendered command to clipboard",
            zh_cn: "复制渲染后的命令到剪贴板",
        },
        TooltipMoveStepUp => "tooltip.move_step_up" {
            en: "Move step up",
            zh_cn: "上移步骤",
        },
        TooltipMoveStepDown => "tooltip.move_step_down" {
            en: "Move step down",
            zh_cn: "下移步骤",
        },
        TooltipRemoveStep => "tooltip.remove_step" {
            en: "Remove step",
            zh_cn: "删除步骤",
        },
        StepStatusCopied => "step.status.copied" {
            en: "Copied",
            zh_cn: "已复制",
        },
        StepStatusInserted => "step.status.inserted" {
            en: "Inserted",
            zh_cn: "已插入",
        },
        StepStatusExecuted => "step.status.executed" {
            en: "Dispatched",
            zh_cn: "已发送",
        },
        StepCountBadge => "step.count_badge" (fn step_count_badge(count)) {
            en: "{count, plural, one {# step} other {# steps}}",
            zh_cn: "{count} 步",
        },
        StepBadge => "step.badge" (fn step_badge(num)) {
            en: "Step {num}",
            zh_cn: "步骤 {num}",
        },
        ParamPlaceholder => "param.placeholder" (fn param_placeholder(name)) {
            en: "Value for {name}…",
            zh_cn: "输入 {name} 的值…",
        },
        PickerImportMdTitle => "picker.import_md_title" {
            en: "Import Markdown Runbook (.md)",
            zh_cn: "选择要导入的 Markdown 操作手册 (.md)",
        },
        PickerImportWarpTitle => "picker.import_warp_title" {
            en: "Import Warp Workflow (.yaml / .yml)",
            zh_cn: "选择要导入的 Warp 工作流 (.yaml / .yml)",
        },
        PickerExportMdTitle => "picker.export_md_title" {
            en: "Export Runbook as Markdown (.md)",
            zh_cn: "将操作手册导出为 Markdown (.md)",
        },
        EditorTitleNew => "editor.title_new" {
            en: "New Runbook",
            zh_cn: "新建操作手册",
        },
        EditorTitleEdit => "editor.title_edit" {
            en: "Edit Runbook",
            zh_cn: "编辑操作手册",
        },
        EditorFieldName => "editor.field_name" {
            en: "Runbook Name",
            zh_cn: "手册名称",
        },
        EditorFieldNamePlaceholder => "editor.field_name_placeholder" {
            en: "e.g. Deploy Service Rollout",
            zh_cn: "例如：服务发布回滚检查",
        },
        EditorFieldDescription => "editor.field_description" {
            en: "Description",
            zh_cn: "简介说明",
        },
        EditorFieldDescriptionPlaceholder => "editor.field_description_placeholder" {
            en: "Short overview shown at the top of the runbook",
            zh_cn: "显示在手册顶部的简短用途说明",
        },
        EditorFieldTags => "editor.field_tags" {
            en: "Tags (comma-separated)",
            zh_cn: "标签（逗号分隔）",
        },
        EditorFieldTagsPlaceholder => "editor.field_tags_placeholder" {
            en: "deploy, kubernetes, ops",
            zh_cn: "deploy, kubernetes, ops",
        },
        EditorStepTitlePlaceholder => "editor.step_title_placeholder" {
            en: "Step title…",
            zh_cn: "步骤标题…",
        },
        EditorStepNotesPlaceholder => "editor.step_notes_placeholder" {
            en: "Optional Markdown notes explaining this step…",
            zh_cn: "可选的说明备注…",
        },
        EditorStepLangPlaceholder => "editor.step_lang_placeholder" {
            en: "bash",
            zh_cn: "bash",
        },
        EditorStepCommandPlaceholder => "editor.step_command_placeholder" {
            en: "Command template (supports {{var|prompt|default}} and {{env|choice:dev,prod}})",
            zh_cn: "命令模板（支持 {{var|提示|默认}} 与 {{env|choice:dev,prod}}）",
        },
        ErrNameRequired => "error.name_required" {
            en: "Runbook name cannot be empty.",
            zh_cn: "操作手册名称不能为空。",
        },
        ErrStepRequired => "error.step_required" {
            en: "Add at least one step with a non-empty command.",
            zh_cn: "请至少添加一个包含非空命令的步骤。",
        },
        ErrLibraryFull => "error.library_full" {
            en: "Runbook library is full (maximum 1,024 runbooks). Delete an unused runbook first.",
            zh_cn: "操作手册数量已达上限（最多 1,024 份），请先删除不再使用的手册。",
        },
        ErrNoActiveSession => "error.no_active_session" {
            en: "No active terminal session to receive this command.",
            zh_cn: "当前没有可接收此命令的活跃终端会话。",
        },
        ErrNoRunbookSelected => "error.no_runbook_selected" {
            en: "Select a runbook before exporting.",
            zh_cn: "请先选择一份操作手册再导出。",
        },
        ErrImportFailed => "error.import_failed" (fn err_import_failed(detail)) {
            en: "Import failed: {detail}",
            zh_cn: "导入失败：{detail}",
        },
        ErrExportFailed => "error.export_failed" (fn err_export_failed(detail)) {
            en: "Export failed: {detail}",
            zh_cn: "导出失败：{detail}",
        },
        ErrSaveFailed => "error.save_failed" (fn err_save_failed(detail)) {
            en: "Failed to save runbooks: {detail}",
            zh_cn: "保存操作手册失败：{detail}",
        },
        StatusImported => "status.imported" (fn status_imported(applied, skipped)) {
            en: "Imported {applied} runbook(s) ({skipped} skipped).",
            zh_cn: "已导入 {applied} 份操作手册（跳过 {skipped} 份）。",
        },
        StatusExported => "status.exported" (fn status_exported(path)) {
            en: "Exported Markdown runbook to {path}.",
            zh_cn: "已导出 Markdown 操作手册至 {path}。",
        },
        StatusDeleted => "status.deleted" (fn status_deleted(name)) {
            en: "Deleted runbook \"{name}\".",
            zh_cn: "已删除操作手册「{name}」。",
        },
        StatusSaved => "status.saved" (fn status_saved(name)) {
            en: "Saved runbook \"{name}\".",
            zh_cn: "已保存操作手册「{name}」。",
        },
        StatusParamsReset => "status.params_reset" {
            en: "Reset parameter values to defaults.",
            zh_cn: "已将参数值重置为默认值。",
        },
        StatusStepCopied => "status.step_copied" {
            en: "Copied rendered step command to clipboard.",
            zh_cn: "已复制渲染后的步骤命令到剪贴板。",
        },
        StatusStepInserted => "status.step_inserted" {
            en: "Inserted step command into terminal prompt.",
            zh_cn: "已将步骤命令插入终端提示符。",
        },
        StatusStepDispatched => "status.step_dispatched" {
            en: "Dispatched step command through command guard.",
            zh_cn: "已通过安全守卫发送步骤命令。",
        },
        BadgeStarter => "badge.starter" {
            en: "STARTER",
            zh_cn: "示例",
        },
        BadgeCustom => "badge.custom" {
            en: "CUSTOM",
            zh_cn: "自定义",
        },
        CmdToggleDrawer => "cmd.toggle_drawer" {
            en: "Open Runbooks Drawer",
            zh_cn: "打开操作手册抽屉",
        },
        CmdNewRunbook => "cmd.new_runbook" {
            en: "Runbooks: New Runbook…",
            zh_cn: "操作手册：新建操作手册…",
        },
        CmdImportMarkdown => "cmd.import_markdown" {
            en: "Import Runbook…",
            zh_cn: "导入操作手册…",
        },
        CmdImportWarp => "cmd.import_warp" {
            en: "Import Warp Workflow…",
            zh_cn: "导入 Warp 工作流…",
        },
        CmdExportMarkdown => "cmd.export_markdown" {
            en: "Export Runbook…",
            zh_cn: "导出操作手册…",
        },
    }
}

pawsh_core::define_catalog! {
    /// Command Palette localization keys for `pawsh.runbooks` under the `cmd.*` namespace.
    pub catalog RunbooksCmdKey (namespace = "cmd") {
        ToggleDrawerTitle => "pawsh.runbooks.toggle_drawer.title" {
            en: "Open Runbooks Drawer",
            zh_cn: "打开操作手册抽屉",
        },
        ToggleDrawerDesc => "pawsh.runbooks.toggle_drawer.desc" {
            en: "Show or hide the interactive Runbooks sidebar drawer",
            zh_cn: "显示或隐藏交互式操作手册侧边抽屉",
        },
        NewRunbookTitle => "pawsh.runbooks.new_runbook.title" {
            en: "Runbooks: New Runbook…",
            zh_cn: "操作手册：新建操作手册…",
        },
        NewRunbookDesc => "pawsh.runbooks.new_runbook.desc" {
            en: "Create a new parameterized multi-step runbook",
            zh_cn: "创建新的参数化多步骤操作手册",
        },
        ImportMarkdownTitle => "pawsh.runbooks.import_markdown.title" {
            en: "Import Runbook…",
            zh_cn: "导入操作手册…",
        },
        ImportMarkdownDesc => "pawsh.runbooks.import_markdown.desc" {
            en: "Import a native Markdown (.md) runbook file",
            zh_cn: "导入原生 Markdown (.md) 格式操作手册",
        },
        ImportWarpTitle => "pawsh.runbooks.import_warp_yaml.title" {
            en: "Import Warp Workflow…",
            zh_cn: "导入 Warp 工作流…",
        },
        ImportWarpDesc => "pawsh.runbooks.import_warp_yaml.desc" {
            en: "Import a Warp workflow (.yaml / .yml) into Runbooks",
            zh_cn: "导入 Warp 工作流 (.yaml / .yml) 至操作手册",
        },
        ExportMarkdownTitle => "pawsh.runbooks.export_markdown.title" {
            en: "Export Runbook…",
            zh_cn: "导出操作手册…",
        },
        ExportMarkdownDesc => "pawsh.runbooks.export_markdown.desc" {
            en: "Export the selected runbook as a Markdown (.md) file",
            zh_cn: "将当前选中的操作手册导出为 Markdown (.md) 文件",
        },
    }
}

/// Combined English (`en`) and Simplified Chinese (`zh-CN`) translation bundles for `pawsh.runbooks`.
pub const BUNDLES: &[TranslationBundle] = &[
    RunbooksKey::BUNDLE_EN,
    RunbooksKey::BUNDLE_ZH_CN,
    RunbooksCmdKey::BUNDLE_EN,
    RunbooksCmdKey::BUNDLE_ZH_CN,
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn en_and_zh_cn_runbooks_catalogs_have_exact_key_parity() {
        pawsh_core::assert_catalog_valid!(RunbooksKey);
        pawsh_core::assert_catalog_valid!(RunbooksCmdKey);
        assert_eq!(BUNDLES.len(), 4);
    }
}
