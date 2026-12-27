//! English (`en`) and Simplified Chinese (`zh-CN`) typed translation catalogs for `pawsh.runbooks`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    /// Typed translation keys for the `runbooks.*` namespace.
    pub catalog RunbooksKey (namespace = "runbooks", catalog = "runbooks") {
        PluginName => "plugin.name",
        PluginDescription => "plugin.description",
        SyncLabel => "sync.label",
        DrawerTitle => "drawer.title",
        DrawerSearchPlaceholder => "drawer.search_placeholder",
        DrawerAllTags => "drawer.all_tags",
        DrawerLibrarySection => "drawer.library_section",
        DrawerParamsSection => "drawer.params_section",
        DrawerStepsSection => "drawer.steps_section",
        DrawerEmptyTitle => "drawer.empty_title",
        DrawerSelectHint => "drawer.select_hint",
        DrawerConflictLabel => "drawer.conflict_label",
        ConflictRename => "conflict.rename",
        ConflictSkip => "conflict.skip",
        ConflictOverwrite => "conflict.overwrite",
        ActionNew => "action.new",
        ActionEdit => "action.edit",
        ActionDelete => "action.delete",
        ActionImportMd => "action.import_md",
        ActionImportWarp => "action.import_warp",
        ActionExportMd => "action.export_md",
        ActionResetParams => "action.reset_params",
        ActionClear => "action.clear",
        ActionCopy => "action.copy",
        ActionInsert => "action.insert",
        ActionRun => "action.run",
        ActionAddStep => "action.add_step",
        TooltipToggleDrawer => "tooltip.toggle_drawer",
        TooltipNewRunbook => "tooltip.new_runbook",
        TooltipImportMd => "tooltip.import_md",
        TooltipImportWarp => "tooltip.import_warp",
        TooltipExportMd => "tooltip.export_md",
        TooltipEditRunbook => "tooltip.edit_runbook",
        TooltipDeleteRunbook => "tooltip.delete_runbook",
        TooltipRunGuarded => "tooltip.run_guarded",
        TooltipInsertPrompt => "tooltip.insert_prompt",
        TooltipCopyStep => "tooltip.copy_step",
        TooltipMoveStepUp => "tooltip.move_step_up",
        TooltipMoveStepDown => "tooltip.move_step_down",
        TooltipRemoveStep => "tooltip.remove_step",
        StepStatusCopied => "step.status.copied",
        StepStatusInserted => "step.status.inserted",
        StepStatusExecuted => "step.status.executed",
        StepCountBadge => "step.count_badge" (fn step_count_badge(count)),
        StepBadge => "step.badge" (fn step_badge(num)),
        ParamPlaceholder => "param.placeholder" (fn param_placeholder(name)),
        PickerImportMdTitle => "picker.import_md_title",
        PickerImportWarpTitle => "picker.import_warp_title",
        PickerExportMdTitle => "picker.export_md_title",
        EditorTitleNew => "editor.title_new",
        EditorTitleEdit => "editor.title_edit",
        EditorFieldName => "editor.field_name",
        EditorFieldNamePlaceholder => "editor.field_name_placeholder",
        EditorFieldDescription => "editor.field_description",
        EditorFieldDescriptionPlaceholder => "editor.field_description_placeholder",
        EditorFieldTags => "editor.field_tags",
        EditorFieldTagsPlaceholder => "editor.field_tags_placeholder",
        EditorStepTitlePlaceholder => "editor.step_title_placeholder",
        EditorStepNotesPlaceholder => "editor.step_notes_placeholder",
        EditorStepLangPlaceholder => "editor.step_lang_placeholder",
        EditorStepCommandPlaceholder => "editor.step_command_placeholder",
        ErrNameRequired => "error.name_required",
        ErrStepRequired => "error.step_required",
        ErrLibraryFull => "error.library_full",
        ErrNoActiveSession => "error.no_active_session",
        ErrNoRunbookSelected => "error.no_runbook_selected",
        ErrImportFailed => "error.import_failed" (fn err_import_failed(detail)),
        ErrExportFailed => "error.export_failed" (fn err_export_failed(detail)),
        ErrSaveFailed => "error.save_failed" (fn err_save_failed(detail)),
        StatusImported => "status.imported" (fn status_imported(applied, skipped)),
        StatusExported => "status.exported" (fn status_exported(path)),
        StatusDeleted => "status.deleted" (fn status_deleted(name)),
        StatusSaved => "status.saved" (fn status_saved(name)),
        StatusParamsReset => "status.params_reset",
        StatusStepCopied => "status.step_copied",
        StatusStepInserted => "status.step_inserted",
        StatusStepDispatched => "status.step_dispatched",
        BadgeStarter => "badge.starter",
        BadgeCustom => "badge.custom",
        CmdToggleDrawer => "cmd.toggle_drawer",
        CmdNewRunbook => "cmd.new_runbook",
        CmdImportMarkdown => "cmd.import_markdown",
        CmdImportWarp => "cmd.import_warp",
        CmdExportMarkdown => "cmd.export_markdown",
    }
}

pawsh_core::define_catalog! {
    /// Command Palette localization keys for `pawsh.runbooks` under the `cmd.*` namespace.
    pub catalog RunbooksCmdKey (namespace = "cmd", catalog = "cmd") {
        ToggleDrawerTitle => "pawsh.runbooks.toggle_drawer.title",
        ToggleDrawerDesc => "pawsh.runbooks.toggle_drawer.desc",
        NewRunbookTitle => "pawsh.runbooks.new_runbook.title",
        NewRunbookDesc => "pawsh.runbooks.new_runbook.desc",
        ImportMarkdownTitle => "pawsh.runbooks.import_markdown.title",
        ImportMarkdownDesc => "pawsh.runbooks.import_markdown.desc",
        ImportWarpTitle => "pawsh.runbooks.import_warp_yaml.title",
        ImportWarpDesc => "pawsh.runbooks.import_warp_yaml.desc",
        ExportMarkdownTitle => "pawsh.runbooks.export_markdown.title",
        ExportMarkdownDesc => "pawsh.runbooks.export_markdown.desc",
    }
}

/// Combined English (`en`) and Simplified Chinese (`zh-CN`) translation bundles for `pawsh.runbooks`.
pub const BUNDLES: &[TranslationBundle] =
    pawsh_core::concat_bundles!(RunbooksKey::BUNDLES, RunbooksCmdKey::BUNDLES);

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
