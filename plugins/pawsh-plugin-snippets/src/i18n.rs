//! English (`en`) and Simplified Chinese (`zh-CN`) typed translation catalogs for `pawsh.snippets`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    /// Typed translation keys for the `snippets.*` namespace.
    pub catalog SnippetsKey (namespace = "snippets", catalog = "snippets") {
        PluginName => "plugin.name",
        PluginDescription => "plugin.description",
        SyncLabel => "sync.label",
        DrawerTitle => "drawer.title",
        DrawerSubtitle => "drawer.subtitle" (fn drawer_subtitle(count)),
        DrawerSearchPlaceholder => "drawer.search_placeholder",
        DrawerFavorites => "drawer.favorites",
        DrawerAllSnippets => "drawer.all_snippets",
        DrawerUncategorized => "drawer.uncategorized",
        DrawerFolders => "drawer.folders",
        DrawerNewFolderPlaceholder => "drawer.new_folder_placeholder",
        DrawerRenameFolderPlaceholder => "drawer.rename_folder_placeholder",
        DrawerEmptyTitle => "drawer.empty_title",
        DrawerNoSession => "drawer.no_session",
        DrawerBroadcastCount => "drawer.broadcast_count" (fn drawer_broadcast_count(count)),
        ActionNewSnippet => "action.new_snippet",
        ActionQuickRun => "action.quick_run",
        ActionNewFolder => "action.new_folder",
        ActionRenameFolder => "action.rename_folder",
        ActionDeleteFolder => "action.delete_folder",
        ActionInsert => "action.insert",
        ActionExecute => "action.execute",
        ActionBroadcast => "action.broadcast",
        ActionEdit => "action.edit",
        ActionDelete => "action.delete",
        ActionFavorite => "action.favorite",
        ActionSave => "action.save",
        ActionCancel => "action.cancel",
        ActionClose => "action.close",
        ActionClear => "action.clear",
        ModeInsert => "mode.insert",
        ModeExecute => "mode.execute",
        ModeBroadcast => "mode.broadcast",
        ModeHostGroup => "mode.host_group",
        TooltipHostGroup => "tooltip.host_group",
        TooltipImportExport => "tooltip.import_export",
        TooltipGroupSummary => "tooltip.group_summary",
        TooltipToggleDrawer => "tooltip.toggle_drawer",
        TooltipInsert => "tooltip.insert",
        TooltipExecute => "tooltip.execute",
        TooltipBroadcast => "tooltip.broadcast",
        TooltipQuickRun => "tooltip.quick_run",
        TooltipNewSnippet => "tooltip.new_snippet",
        TooltipAddFolder => "tooltip.add_folder",
        TooltipRenameFolder => "tooltip.rename_folder",
        TooltipDeleteFolder => "tooltip.delete_folder",
        TooltipFavorite => "tooltip.favorite",
        TooltipEdit => "tooltip.edit",
        TooltipDelete => "tooltip.delete",
        QuickRunTitle => "quick_run.title",
        QuickRunSubtitle => "quick_run.subtitle",
        QuickRunPlaceholder => "quick_run.placeholder",
        QuickRunVarsBadge => "quick_run.vars_badge" (fn quick_run_vars_badge(count)),
        QuickRunEmpty => "quick_run.empty",
        PromptTitle => "prompt.title",
        PromptPreview => "prompt.preview",
        PromptRememberDefaults => "prompt.remember_defaults",
        PromptPlaceholder => "prompt.placeholder" (fn prompt_placeholder(name)),
        PromptHintKeys => "prompt.hint_keys",
        EditorTitleNew => "editor.title_new",
        EditorTitleEdit => "editor.title_edit",
        EditorFieldTitle => "editor.field.title",
        EditorFieldFolder => "editor.field.folder",
        EditorFieldTags => "editor.field.tags",
        EditorFieldDescription => "editor.field.description",
        EditorFieldCommand => "editor.field.command",
        EditorFieldShell => "editor.field.shell",
        EditorFieldOs => "editor.field.os",
        EditorFieldFavorite => "editor.field.favorite",
        EditorFieldAutoExecute => "editor.field.auto_execute",
        EditorPlaceholderTitle => "editor.placeholder.title",
        EditorPlaceholderFolder => "editor.placeholder.folder",
        EditorPlaceholderTags => "editor.placeholder.tags",
        EditorPlaceholderDescription => "editor.placeholder.description",
        EditorPlaceholderCommand => "editor.placeholder.command",
        EditorVarsHelp => "editor.vars_help",
        PromptChoiceHint => "prompt.choice_hint",
        PromptChoiceDropdown => "prompt.choice_dropdown" (fn prompt_choice_dropdown(count)),
        IoTitle => "io.title",
        IoTabExport => "io.tab_export",
        IoTabImport => "io.tab_import",
        IoFormatLabel => "io.format_label",
        IoScopeLabel => "io.scope_label",
        IoScopeAll => "io.scope_all",
        IoScopeCurrent => "io.scope_current",
        IoExportCount => "io.export_count" (fn io_export_count(count)),
        IoActionChooseExport => "io.action_choose_export",
        IoActionChooseImport => "io.action_choose_import",
        IoImportHint => "io.import_hint",
        IoPreviewSummary => "io.preview_summary" (fn io_preview_summary(new_count, conflict_count)),
        IoConflictModeLabel => "io.conflict_mode_label",
        IoConflictSkip => "io.conflict_skip",
        IoConflictOverwrite => "io.conflict_overwrite",
        IoConflictRename => "io.conflict_rename",
        IoActionConfirmImport => "io.action_confirm_import",
        StatusExported => "status.exported" (fn status_exported(count, file)),
        StatusImported => "status.imported" (fn status_imported(added, overwritten, renamed, skipped)),
        GroupConfirmTitle => "group.confirm_title",
        GroupSelectLabel => "group.select_label",
        GroupEmptyTitle => "group.empty_title",
        GroupTargetsHeader => "group.targets_header" (fn group_targets_header(count)),
        GroupSessionLive => "group.session_live",
        GroupSessionConnect => "group.session_connect",
        GroupConcurrencyLabel => "group.concurrency_label",
        GroupTimeoutLabel => "group.timeout_label",
        GroupRedactLabel => "group.redact_label",
        GroupHazardSafe => "group.hazard_safe",
        GroupHazardCaution => "group.hazard_caution",
        GroupHazardDangerous => "group.hazard_dangerous",
        GroupHazardCritical => "group.hazard_critical",
        GroupCheckboxConfirm => "group.checkbox_confirm",
        GroupTypedPrompt => "group.typed_prompt" (fn group_typed_prompt(phrase)),
        GroupActionRun => "group.action_run" (fn group_action_run(count)),
        GroupSummaryTitle => "group.summary_title",
        GroupSearchPlaceholder => "group.search_placeholder",
        GroupFilterAll => "group.filter_all",
        GroupFilterSucceeded => "group.filter_succeeded",
        GroupFilterFailed => "group.filter_failed",
        GroupFilterRunning => "group.filter_running",
        GroupActionCancelRun => "group.action_cancel_run",
        GroupActionRetryFailed => "group.action_retry_failed",
        GroupActionCopyReport => "group.action_copy_report",
        GroupActionExportReport => "group.action_export_report",
        GroupActionExportMd => "group.action_export_md",
        GroupActionExportJson => "group.action_export_json",
        GroupStatusPending => "group.status_pending",
        GroupStatusRunning => "group.status_running",
        GroupStatusOk => "group.status_ok",
        GroupStatusFailed => "group.status_failed",
        GroupStatusTimedOut => "group.status_timed_out",
        GroupStatusCancelled => "group.status_cancelled",
        GroupExitCode => "group.exit_code" (fn group_exit_code(code)),
        GroupStatusSavedReport => "group.status_saved_report" (fn group_status_saved_report(file)),
        ErrOpenSaveDialog => "err.open_save_dialog" (fn err_open_save_dialog(err)),
        ErrOpenFilePicker => "err.open_file_picker" (fn err_open_file_picker(err)),
        GroupRedactedBadge => "group.redacted_badge" (fn group_redacted_badge(count)),
        GroupStatusCopied => "group.status_copied",
        GroupStatusNoOutput => "group.status_no_output",
        EditorErrTitleRequired => "editor.err.title_required",
        EditorErrCommandRequired => "editor.err.command_required",
        ShellAny => "shell.any",
        ShellPosix => "shell.posix",
        ShellBash => "shell.bash",
        ShellZsh => "shell.zsh",
        ShellFish => "shell.fish",
        ShellPowerShell => "shell.powershell",
        ShellCmd => "shell.cmd",
        OsAny => "os.any",
        OsLinux => "os.linux",
        OsMacOs => "os.macos",
        OsWindows => "os.windows",
        StatusInserted => "status.inserted" (fn status_inserted(title)),
        StatusExecuted => "status.executed" (fn status_executed(title)),
        StatusBroadcasted => "status.broadcasted" (fn status_broadcasted(title, count)),
        StatusNoTargets => "status.no_targets",
        StatusFolderCreated => "status.folder_created" (fn status_folder_created(path)),
        StatusFolderRenamed => "status.folder_renamed" (fn status_folder_renamed(path)),
        StatusFolderDeleted => "status.folder_deleted" (fn status_folder_deleted(path)),
    }
}

pawsh_core::define_catalog! {
    /// Command palette localization keys for `pawsh.snippets` under the `cmd.*` namespace.
    pub catalog SnippetsCmdKey (namespace = "cmd", catalog = "cmd") {
        ToggleDrawerTitle => "pawsh.snippets.toggle_drawer.title",
        ToggleDrawerDesc => "pawsh.snippets.toggle_drawer.desc",
        QuickRunTitle => "pawsh.snippets.quick_run.title",
        QuickRunDesc => "pawsh.snippets.quick_run.desc",
        NewSnippetTitle => "pawsh.snippets.new_snippet.title",
        NewSnippetDesc => "pawsh.snippets.new_snippet.desc",
        ImportExportTitle => "pawsh.snippets.import_export.title",
        ImportExportDesc => "pawsh.snippets.import_export.desc",
        RunOnGroupTitle => "pawsh.snippets.run_on_group.title",
        RunOnGroupDesc => "pawsh.snippets.run_on_group.desc",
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
    pawsh_core::concat_bundles!(SnippetsKey::BUNDLES, SnippetsCmdKey::BUNDLES);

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
