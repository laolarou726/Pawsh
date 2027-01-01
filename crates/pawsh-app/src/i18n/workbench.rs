//! Compile-time checked Workbench chrome, modal, toast, and Terminal Pane translation catalog
//! (`core.*` namespace).
//!
//! Absorbs all previously ad-hoc `match locale` strings from `terminal_pane/{hyperlinks,modes,
//! paste_guard,mod}.rs` alongside workbench titlebar tooltips, context menus, close confirmation,
//! command guard modal, config hot-reload toasts, and session recorder export feedback.

pawsh_core::define_catalog! {
    /// Typed Workbench chrome & Terminal Pane translation keys under namespace `"core"`.
    pub catalog WorkbenchKey (namespace = "core", catalog = "workbench") {
        // Terminal right-click context menu
        ContextMenuCopy => "context_menu.copy",
        ContextMenuPaste => "context_menu.paste",
        ContextMenuSelectAll => "context_menu.select_all",
        ContextMenuFind => "context_menu.find",
        ContextMenuClearScrollback => "context_menu.clear_scrollback",

        // Window close confirmation modal
        CloseConfirmTitleWindow => "close_confirm.title_window",
        CloseConfirmTitleQuit => "close_confirm.title_quit",
        CloseConfirmSubtitleOne => "close_confirm.subtitle_one",
        CloseConfirmSubtitleMany => "close_confirm.subtitle_many" (fn close_confirm_subtitle_many(count)),
        CloseConfirmSubtitle => "close_confirm.subtitle" (fn close_confirm_subtitle(count)),
        CloseConfirmBadgeSsh => "close_confirm.badge_ssh",
        CloseConfirmMoreSessions => "close_confirm.more_sessions" (fn close_confirm_more_sessions(count)),
        CloseConfirmDontAskAgain => "close_confirm.dont_ask_again",
        CloseConfirmCancel => "close_confirm.cancel",
        CloseConfirmWindow => "close_confirm.confirm_window",
        CloseConfirmQuit => "close_confirm.confirm_quit",

        // Workbench chrome & titlebar icon tooltips
        TooltipNewLocalTab => "tooltip.new_local_tab",
        TooltipTerminalProfiles => "tooltip.terminal_profiles",
        TooltipPreferences => "tooltip.preferences",
        TooltipCloseTab => "tooltip.close_tab",
        TooltipDismiss => "tooltip.dismiss",
        TooltipMinimize => "tooltip.minimize",
        TooltipMaximize => "tooltip.maximize",
        TooltipCloseWindow => "tooltip.close_window",
        TooltipRefreshProfiles => "tooltip.refresh_profiles",
        TooltipOpenInSplit => "tooltip.open_in_split",
        TooltipAlwaysOnTop => "tooltip.always_on_top",
        TooltipUnpinAlwaysOnTop => "tooltip.unpin_always_on_top",
        TooltipExitQuakeMode => "tooltip.exit_quake_mode",
        TooltipQuakeKeepOpenPin => "tooltip.quake_keep_open_pin",
        TooltipQuakeKeepOpenUnpin => "tooltip.quake_keep_open_unpin",
        TooltipNewWindow => "tooltip.new_window",
        ProfilesNewWindow => "profiles.new_window",
        WorkspaceFoldersTitle => "workspace_folders.title",
        WorkspaceFoldersEmpty => "workspace_folders.empty",
        WorkspaceFoldersOpenPicker => "workspace_folders.open_picker",
        WorkspaceFoldersPin => "workspace_folders.pin",
        WorkspaceFoldersUnpin => "workspace_folders.unpin",
        WorkspaceFoldersMissing => "workspace_folders.missing" (fn workspace_folders_missing(path)),
        WorkingFolderLabel => "working_folder.label",
        WorkingFolderDefault => "working_folder.default",
        WorkingFolderCurrent => "working_folder.current",
        WorkingFolderBrowse => "working_folder.browse",
        WorkingFolderClear => "working_folder.clear",
        WorkingFolderCurrentTooltip => "working_folder.current_tooltip" (fn working_folder_current_tooltip(path)),
        WorkingFolderCurrentUnavailable => "working_folder.current_unavailable",
        TooltipChooseWorkingFolder => "working_folder.choose_for_profile",
        WorkingFolderPickerForProfile => "working_folder.picker_for_profile" (fn working_folder_picker_for_profile(profile)),
        WorkingFolderOpenSplitPicker => "working_folder.open_split_picker",
        WorkingFolderUseForProfiles => "working_folder.use_for_profiles",
        WorkingFolderCustomMissing => "working_folder.custom_missing" (fn working_folder_custom_missing(path)),
        DragBadgeNewWindow => "drag.badge_new_window",
        DragBadgeMoveToWindow => "drag.badge_move_to_window",
        DropOverlayMoveTab => "drop_overlay.move_tab" (fn drop_overlay_move_tab(title)),
        DropOverlayMoveGroup => "drop_overlay.move_group" (fn drop_overlay_move_group(name, count)),
        SplitDropLeft => "split_drop.left",
        SplitDropRight => "split_drop.right",
        SplitDropTop => "split_drop.top",
        SplitDropBottom => "split_drop.bottom",

        // Plugin tabs & standalone windows
        PluginViewUnavailable => "plugin_view.unavailable",
        NoticeDismiss => "notice.dismiss",

        // Production dangerous command guard modal (P0.5)
        CmdGuardTitle => "cmd_guard.title",
        CmdGuardTitleBlocked => "cmd_guard.title_blocked",
        CmdGuardSubtitle => "cmd_guard.subtitle",
        CmdGuardSubtitleBlocked => "cmd_guard.subtitle_blocked",
        CmdGuardCommandLabel => "cmd_guard.command_label",
        CmdGuardSeverityCritical => "cmd_guard.severity.critical",
        CmdGuardSeverityHigh => "cmd_guard.severity.high",
        CmdGuardSeverityWarning => "cmd_guard.severity.warning",
        CmdGuardTypeToConfirm => "cmd_guard.type_to_confirm" (fn cmd_guard_type_to_confirm(phrase)),
        CmdGuardClearAndCancel => "cmd_guard.clear_and_cancel",
        CmdGuardCancel => "cmd_guard.cancel",
        CmdGuardExecute => "cmd_guard.execute",

        // External configuration hot-reload toasts (P0.7) & read-only recovery banner (P1.2)
        ConfigReloadReloaded => "config_reload.reloaded",
        ConfigReloadFailed => "config_reload.failed" (fn config_reload_failed(file, error)),
        ConfigRecoveryTitle => "config_recovery.title",
        ConfigRecoveryLocation => "config_recovery.location" (fn config_recovery_location(line, col)),
        ConfigRecoveryDetailWithBackup => "config_recovery.detail_with_backup" (fn config_recovery_detail_with_backup(error, backup)),
        ConfigRecoveryDetailNoBackup => "config_recovery.detail_no_backup" (fn config_recovery_detail_no_backup(error)),
        ConfigRecoveryOpenFile => "config_recovery.open_file",
        ConfigRecoveryReload => "config_recovery.reload",
        ConfigRecoveryReset => "config_recovery.reset",
        ConfigRecoveryReloadSuccess => "config_recovery.reload_success",
        ConfigRecoveryReloadFailed => "config_recovery.reload_failed" (fn config_recovery_reload_failed(error)),
        ConfigRecoveryReloadFailedLoc => "config_recovery.reload_failed_loc" (fn config_recovery_reload_failed_loc(line, col, error)),
        ConfigRecoveryResetSuccess => "config_recovery.reset_success",
        ConfigRecoveryResetSuccessWithBackup => "config_recovery.reset_success_with_backup" (fn config_recovery_reset_success_with_backup(backup)),
        ConfigRecoveryResetFailed => "config_recovery.reset_failed" (fn config_recovery_reset_failed(error)),
        ConfigRecoveryOpenFailed => "config_recovery.open_failed" (fn config_recovery_open_failed(error)),
        ConfigRecoveryBannerA11y => "config_recovery.banner_a11y" (fn config_recovery_banner_a11y(detail)),

        // Session recorder export feedback
        RecorderExportSaved => "recorder.export.saved" (fn recorder_export_saved(format, path)),
        RecorderExportNoSession => "recorder.export.no_session",
        RecorderExportFailed => "recorder.export.failed" (fn recorder_export_failed(error)),

        // OSC 133 prompt navigation & command action feedback (P2.1)
        PromptNavNoMarks => "prompt_nav.no_marks",
        PromptNavAtFirst => "prompt_nav.at_first",
        PromptNavAtLast => "prompt_nav.at_last",
        PromptNavNoCompletedOutput => "prompt_nav.no_completed_output",
        PromptNavEmptyOutput => "prompt_nav.empty_output",
        PromptNavSelectedOutput => "prompt_nav.selected_output",
        PromptNavCopiedOutput => "prompt_nav.copied_output",
        PromptNavNoLastCommand => "prompt_nav.no_last_command",
        PromptNavCopiedCommand => "prompt_nav.copied_command",
        PromptNavRerunAltScreen => "prompt_nav.rerun_alt_screen",

        // Terminal pane hyperlinks (absorbed from terminal_pane/hyperlinks.rs & mod.rs)
        PaneLinkHintClickOpen => "pane.link.hint_click_open",
        PaneLinkHintModClickOpen => "pane.link.hint_mod_click_open",
        PaneLinkOpen => "pane.link.open",
        PaneLinkCopy => "pane.link.copy",
        PaneLinkOpenFailed => "pane.link.open_failed" (fn pane_link_open_failed(error)),

        // Terminal pane Vi / Copy Mode & Quick Select Hints (absorbed from terminal_pane/modes.rs & mod.rs)
        PaneViHelp => "pane.vi.help",
        PaneViMenuLabel => "pane.vi.menu_label",
        PaneViYankedBanner => "pane.vi.yanked_banner",
        PaneViSearchMatches => "pane.vi.search_matches" (fn pane_vi_search_matches(query, count)),
        PaneViSearchPosition => "pane.vi.search_position" (fn pane_vi_search_position(prefix, query, index, total)),
        PaneViSearchNotFound => "pane.vi.search_not_found" (fn pane_vi_search_not_found(query)),
        PaneViSearchNotFoundDir => "pane.vi.search_not_found_dir" (fn pane_vi_search_not_found_dir(prefix, query)),
        PaneHintsBadge => "pane.hints.badge",
        PaneHintsHelp => "pane.hints.help",
        PaneHintsMenuLabel => "pane.hints.menu_label",
        PaneHintsNoneInViewport => "pane.hints.none_in_viewport",
        PaneHintsOpened => "pane.hints.opened" (fn pane_hints_opened(target)),
        PaneHintsCopied => "pane.hints.copied" (fn pane_hints_copied(target)),

        // Terminal pane OSC 52 clipboard-read prompt (absorbed from terminal_pane/modes.rs)
        PaneOsc52Title => "pane.osc52.title",
        PaneOsc52Subtitle => "pane.osc52.subtitle",
        PaneOsc52AllowOnce => "pane.osc52.allow_once",
        PaneOsc52Deny => "pane.osc52.deny",

        // Terminal pane multi-line paste safety modal (absorbed from terminal_pane/paste_guard.rs)
        PanePasteGuardTitle => "pane.paste_guard.title",
        PanePasteGuardSubtitleNormal => "pane.paste_guard.subtitle_normal",
        PanePasteGuardSubtitleProtected => "pane.paste_guard.subtitle_protected",
        PanePasteGuardProtectedBadge => "pane.paste_guard.protected_badge",
        PanePasteGuardEditOff => "pane.paste_guard.edit_off",
        PanePasteGuardEditOn => "pane.paste_guard.edit_on",
        PanePasteGuardSingleLineLabel => "pane.paste_guard.single_line_label",
        PanePasteGuardCancel => "pane.paste_guard.cancel",
        PanePasteGuardPasteSingle => "pane.paste_guard.paste_single",
        PanePasteGuardPaste => "pane.paste_guard.paste",
        PanePasteGuardLineCount => "pane.paste_guard.line_count" (fn pane_paste_guard_line_count(count)),

        // Ctrl+R Pawsh Command History fuzzy search overlay (P2.4)
        HistoryOverlayTitle => "history.overlay.title",
        HistoryOverlayPlaceholder => "history.overlay.placeholder",
        HistoryOverlayMatchCount => "history.overlay.match_count" (fn history_overlay_match_count(count)),
        HistoryFilterThisDir => "history.filter.this_dir",
        HistoryFilterThisHost => "history.filter.this_host",
        HistoryFilterFailedOnly => "history.filter.failed_only",
        HistoryFilterDateAll => "history.filter.date.all",
        HistoryFilterDateToday => "history.filter.date.today",
        HistoryFilterDate7d => "history.filter.date.7d",
        HistoryFilterDate30d => "history.filter.date.30d",
        HistoryEmptyTitle => "history.empty.title",
        HistoryDetailCommand => "history.detail.command",
        HistoryDetailExitOk => "history.detail.exit_ok",
        HistoryDetailExitCode => "history.detail.exit_code" (fn history_detail_exit_code(code)),
        HistoryDetailExitUnknown => "history.detail.exit_unknown",
        HistoryActionInsert => "history.action.insert",
        HistoryActionRun => "history.action.run",
        HistoryActionDelete => "history.action.delete",
        HistoryActionClose => "history.action.close",
        HistoryClearTitle => "history.clear_modal.title",
        HistoryClearBody => "history.clear_modal.body",
        HistoryClearCancel => "history.clear_modal.cancel",
        HistoryClearConfirm => "history.clear_modal.confirm",
        HistoryClearedToast => "history.cleared.toast",
        HistoryDeleteFailedToast => "history.delete.failed_toast" (fn history_delete_failed_toast(error)),
        HistoryClearFailedToast => "history.clear.failed_toast" (fn history_clear_failed_toast(error)),
        HistoryCtrlRModeInterceptToast => "history.ctrl_r_mode.intercept_toast",
        HistoryCtrlRModeOffToast => "history.ctrl_r_mode.off_toast",

        // External Pawsh MCP Server approval modal (P3.4)
        McpApprovalTitle => "mcp.approval.title",
        McpApprovalSubtitle => "mcp.approval.subtitle",
        McpApprovalTargetSession => "mcp.approval.target_session",
        McpApprovalParamsLabel => "mcp.approval.params",
        McpApprovalSendEnterWarn => "mcp.approval.send_enter_warn",
        McpApprovalConfirmCheckbox => "mcp.approval.confirm_checkbox",
        McpApprovalCountdown => "mcp.approval.countdown" (fn mcp_approval_countdown(secs)),
        McpApprovalHazardLow => "mcp.approval.hazard.low",
        McpApprovalHazardModerate => "mcp.approval.hazard.moderate",
        McpApprovalHazardHigh => "mcp.approval.hazard.high",
        McpApprovalHazardCritical => "mcp.approval.hazard.critical",
        McpApprovalDeny => "mcp.approval.deny",
        McpApprovalApprove => "mcp.approval.approve",
        McpApprovalPreviewListSessions => "mcp.approval.preview_list_sessions",
        McpApprovalPreviewReadScrollback => "mcp.approval.preview_read_scrollback" (fn mcp_approval_preview_read_scrollback(lines)),
        McpApprovalPreviewSendEnter => "mcp.approval.preview_send_enter",
        McpApprovalPreviewSendEmbeddedNewline => "mcp.approval.preview_send_embedded_newline",
        McpApprovalPreviewSendTextOnly => "mcp.approval.preview_send_text_only",

        // In-band terminal file transfer progress modal (P4.1: ZMODEM & trzsz)
        TransferTitleUpload => "transfer.title_upload",
        TransferTitleDownload => "transfer.title_download",
        TransferSubtitleUpload => "transfer.subtitle_upload",
        TransferSubtitleDownload => "transfer.subtitle_download",
        TransferBadgeResumed => "transfer.badge_resumed",
        TransferStageSelecting => "transfer.stage_selecting",
        TransferStageNegotiating => "transfer.stage_negotiating",
        TransferStageTransferring => "transfer.stage_transferring",
        TransferDropHint => "transfer.drop_hint",
        TransferChooseFiles => "transfer.choose_files",
        TransferPickerUploadPrompt => "transfer.picker_upload_prompt",
        TransferPickerUploadDirPrompt => "transfer.picker_upload_dir_prompt",
        TransferPickerDownloadDirPrompt => "transfer.picker_download_dir_prompt",
        TransferMetricTransferred => "transfer.metric_transferred",
        TransferMetricSpeed => "transfer.metric_speed",
        TransferMetricEta => "transfer.metric_eta",
        TransferEtaUnknown => "transfer.eta_unknown",
        TransferFileCount => "transfer.file_count" (fn transfer_file_count(current, total)),
        TransferCancel => "transfer.cancel",
        TransferToastCompleted => "transfer.toast_completed" (fn transfer_toast_completed(proto, files, size)),
        TransferToastCancelled => "transfer.toast_cancelled" (fn transfer_toast_cancelled(proto)),
        TransferToastFailed => "transfer.toast_failed" (fn transfer_toast_failed(proto, error)),

        // Launch Configs & Project Workspaces (P5.1)
        LaunchSectionHeader => "launch.section.header",
        LaunchSaveCurrentBtn => "launch.save_current_btn",
        LaunchManageBtn => "launch.manage_btn",
        LaunchSourceUser => "launch.source.user",
        LaunchSourceRepo => "launch.source.repo",
        LaunchBadgeTrusted => "launch.badge.trusted",
        LaunchBadgeUntrusted => "launch.badge.untrusted",
        LaunchBadgeDigestChanged => "launch.badge.digest_changed",
        LaunchTabsPanesSummary => "launch.tabs_panes_summary" (fn launch_tabs_panes_summary(tabs, panes)),
        LaunchSaveTitle => "launch.save.title",
        LaunchSaveSubtitle => "launch.save.subtitle",
        LaunchSaveNameLabel => "launch.save.name_label",
        LaunchSaveNamePlaceholder => "launch.save.name_placeholder",
        LaunchSaveDescLabel => "launch.save.desc_label",
        LaunchSaveDescPlaceholder => "launch.save.desc_placeholder",
        LaunchSavePreviewLabel => "launch.save.preview_label",
        LaunchSaveOverwriteWarn => "launch.save.overwrite_warn" (fn launch_save_overwrite_warn(name)),
        LaunchSaveEmptyError => "launch.save.empty_error",
        LaunchSaveCancel => "launch.save.cancel",
        LaunchSaveSubmit => "launch.save.submit",
        LaunchSaveSuccessToast => "launch.save.success_toast" (fn launch_save_success_toast(name)),
        LaunchManageTitle => "launch.manage.title",
        LaunchManageSubtitle => "launch.manage.subtitle",
        LaunchManageEmpty => "launch.manage.empty",
        LaunchManageTrustedTitle => "launch.manage.trusted_title",
        LaunchManageNoTrusted => "launch.manage.no_trusted",
        LaunchManageOpenBtn => "launch.manage.open_btn",
        LaunchManageDeleteBtn => "launch.manage.delete_btn",
        LaunchManageRevokeBtn => "launch.manage.revoke_btn",
        LaunchManageCloseBtn => "launch.manage.close_btn",
        WorkspaceTrustTitle => "workspace_trust.title",
        WorkspaceTrustSubtitle => "workspace_trust.subtitle",
        WorkspaceTrustDigestChanged => "workspace_trust.digest_changed",
        WorkspaceTrustRepoLabel => "workspace_trust.repo_label",
        WorkspaceTrustShaLabel => "workspace_trust.sha_label" (fn workspace_trust_sha_label(sha)),
        WorkspaceTrustTabsSection => "workspace_trust.tabs_section",
        WorkspaceTrustSshTargetsLabel => "workspace_trust.ssh_targets" (fn workspace_trust_ssh_targets(targets)),
        WorkspaceTrustEnvSection => "workspace_trust.env_section",
        WorkspaceTrustEnvRedactedNote => "workspace_trust.env_redacted",
        WorkspaceTrustCommandsSection => "workspace_trust.commands_section",
        WorkspaceTrustNoCommands => "workspace_trust.no_commands",
        WorkspaceTrustCancelBtn => "workspace_trust.cancel_btn",
        WorkspaceTrustRestrictedBtn => "workspace_trust.restricted_btn",
        WorkspaceTrustApproveBtn => "workspace_trust.approve_btn",
        LaunchOpenedToast => "launch.opened_toast" (fn launch_opened_toast(name, tabs, panes)),
        LaunchRestrictedToast => "launch.restricted_toast" (fn launch_restricted_toast(name)),
        LaunchNotFoundToast => "launch.not_found_toast" (fn launch_not_found_toast(name)),
        LaunchDeletedToast => "launch.deleted_toast" (fn launch_deleted_toast(name)),
        LaunchSshDisabledToast => "launch.ssh_disabled_toast" (fn launch_ssh_disabled_toast(target)),
        LaunchSshNotFoundToast => "launch.ssh_not_found_toast" (fn launch_ssh_not_found_toast(target)),
        LaunchTrustRevokedToast => "launch.trust_revoked_toast" (fn launch_trust_revoked_toast(repo)),
        LaunchWorkspaceErrorToast => "launch.workspace_error_toast" (fn launch_workspace_error_toast(err)),
        LaunchPersistErrorToast => "launch.persist_error_toast" (fn launch_persist_error_toast(err)),
        LaunchTrustPersistErrorToast => "launch.trust_persist_error_toast" (fn launch_trust_persist_error_toast(err)),
        LaunchStartupGuardBusyToast => "launch.startup_guard_busy_toast" (fn launch_startup_guard_busy_toast(cmd)),
        LaunchPaletteTitle => "launch.palette.title" (fn launch_palette_title(name)),
        LaunchPaletteRepoTitle => "launch.palette.repo_title" (fn launch_palette_repo_title(name, folder)),
        LaunchPaletteDescWithSummary => "launch.palette.desc_with_summary" (fn launch_palette_desc_with_summary(desc, summary)),
        LaunchSaveTabFallback => "launch.save.tab_fallback" (fn launch_save_tab_fallback(index)),
        LaunchSavePanesShort => "launch.save.panes_short" (fn launch_save_panes_short(panes)),

        // Configurable Left / Right side-panel docking chrome & Command Palette labels (P5.7)
        PanelDockMoveLeft => "panel_dock.move_left",
        PanelDockMoveRight => "panel_dock.move_right",
        PanelDockMoveNamedLeft => "panel_dock.move_named_left" (fn panel_dock_move_named_left(panel)),
        PanelDockMoveNamedRight => "panel_dock.move_named_right" (fn panel_dock_move_named_right(panel)),
        PanelDockToggleNamed => "panel_dock.toggle_named" (fn panel_dock_toggle_named(panel)),
        PanelDockMoveLeftDesc => "panel_dock.move_left_desc",
        PanelDockMoveRightDesc => "panel_dock.move_right_desc",
        PanelDockToggleDesc => "panel_dock.toggle_desc",

        // Post-update automatic rollback notice banner (P6.2)
        UpdateRollbackTitle => "update_rollback.title",
        UpdateRollbackBody => "update_rollback.body" (fn update_rollback_body(failed, restored)),
        UpdateRollbackBannerA11y => "update_rollback.banner_a11y" (fn update_rollback_banner_a11y(detail)),
        UpdateRollbackViewReleases => "update_rollback.view_releases",
        UpdateRollbackDismiss => "update_rollback.dismiss",

        // Unknown-keys & future-config-version non-fatal warning banner (P6.4)
        ConfigUnknownKeysTitle => "config_unknown_keys.title",
        ConfigUnknownKeysFutureTitle => "config_unknown_keys.future_title",
        ConfigUnknownKeysCountBadge => "config_unknown_keys.count_badge" (fn config_unknown_keys_count_badge(count)),
        ConfigUnknownKeysFutureBadge => "config_unknown_keys.future_badge" (fn config_unknown_keys_future_badge(file_ver, supported_ver)),
        ConfigUnknownKeysDetail => "config_unknown_keys.detail" (fn config_unknown_keys_detail(keys)),
        ConfigUnknownKeysDetailMore => "config_unknown_keys.detail_more" (fn config_unknown_keys_detail_more(keys, remaining)),
        ConfigUnknownKeysFutureDetail => "config_unknown_keys.future_detail" (fn config_unknown_keys_future_detail(file_ver, supported_ver)),
        ConfigUnknownKeysOpenConfig => "config_unknown_keys.open_config",
        ConfigUnknownKeysDismiss => "config_unknown_keys.dismiss",
        ConfigUnknownKeysBannerA11y => "config_unknown_keys.banner_a11y" (fn config_unknown_keys_banner_a11y(detail)),

        // Settings bundle Export / Import / Reset feedback & file picker prompts (P6.4)
        SettingsBundleExportSuccess => "settings_bundle.export.success" (fn settings_bundle_export_success(path)),
        SettingsBundleExportSuccessRedacted => "settings_bundle.export.success_redacted" (fn settings_bundle_export_success_redacted(path, count)),
        SettingsBundleExportFailed => "settings_bundle.export.failed" (fn settings_bundle_export_failed(error)),
        SettingsBundleImportPickerPrompt => "settings_bundle.import.picker_prompt",
        SettingsBundleImportInspectFailed => "settings_bundle.import.inspect_failed" (fn settings_bundle_import_inspect_failed(error)),
        SettingsBundleImportSuccess => "settings_bundle.import.success" (fn settings_bundle_import_success(count, backup)),
        SettingsBundleImportFailed => "settings_bundle.import.failed" (fn settings_bundle_import_failed(error)),
        SettingsBundleResetSuccessWithBackup => "settings_bundle.reset.success_with_backup" (fn settings_bundle_reset_success_with_backup(backup)),
        SettingsBundleResetSuccess => "settings_bundle.reset.success",
        SettingsBundleResetFailed => "settings_bundle.reset.failed" (fn settings_bundle_reset_failed(error)),

        // Terminal pane connection & auto-reconnect status overlay
        PaneConnConnecting => "pane.conn.connecting",
        PaneConnAuthenticating => "pane.conn.authenticating",
        PaneConnReconnecting => "pane.conn.reconnecting",
        PaneConnReconnectingAttempt => "pane.conn.reconnecting_attempt" (fn pane_conn_reconnecting_attempt(attempt)),
        PaneConnReconnectingAttemptMax => "pane.conn.reconnecting_attempt_max" (fn pane_conn_reconnecting_attempt_max(attempt, max)),
        PaneConnReconnectingAttemptIn => "pane.conn.reconnecting_attempt_in" (fn pane_conn_reconnecting_attempt_in(attempt, secs)),
        PaneConnReconnectingAttemptMaxIn => "pane.conn.reconnecting_attempt_max_in" (fn pane_conn_reconnecting_attempt_max_in(attempt, max, secs)),
        PaneConnDisconnected => "pane.conn.disconnected",
        PaneConnExited => "pane.conn.exited",
        PaneConnCancelled => "pane.conn.cancelled",
        PaneConnFailed => "pane.conn.failed",
        PaneConnReconnectFailedAttempts => "pane.conn.reconnect_failed_attempts" (fn pane_conn_reconnect_failed_attempts(attempts)),
        PaneConnReconnectFailedAttemptsMax => "pane.conn.reconnect_failed_attempts_max" (fn pane_conn_reconnect_failed_attempts_max(attempts, max)),
        PaneConnReconnected => "pane.conn.reconnected",
        PaneConnReconnectedAfter => "pane.conn.reconnected_after" (fn pane_conn_reconnected_after(secs)),
        PaneConnReconnectNow => "pane.conn.reconnect_now",
        PaneConnReconnect => "pane.conn.reconnect",
        PaneConnRestart => "pane.conn.restart",
        PaneConnCancel => "pane.conn.cancel",
        PaneConnDismiss => "pane.conn.dismiss",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::Locale;

    #[test]
    fn workbench_catalog_is_valid_and_covers_pane_modes() {
        pawsh_core::assert_catalog_valid!(WorkbenchKey);
        assert_eq!(
            WorkbenchKey::close_confirm_subtitle(1usize).format_static(Locale::En),
            "1 running session"
        );
        assert_eq!(
            WorkbenchKey::close_confirm_subtitle(4usize).format_static(Locale::En),
            "4 running sessions"
        );
        assert_eq!(
            WorkbenchKey::pane_paste_guard_line_count(1usize).format_static(Locale::En),
            "1 line"
        );
        assert_eq!(
            WorkbenchKey::pane_paste_guard_line_count(12usize).format_static(Locale::ZhCn),
            "12 行"
        );
        assert_eq!(
            WorkbenchKey::pane_vi_search_matches("err", 1usize).format_static(Locale::En),
            "/err (1 match)"
        );
        assert_eq!(
            WorkbenchKey::pane_vi_search_matches("err", 3usize).format_static(Locale::ZhCn),
            "/err (3 项匹配)"
        );
        assert_eq!(
            WorkbenchKey::pane_vi_search_position("?", "err", 2usize, 5usize)
                .format_static(Locale::En),
            "?err (2/5)"
        );
        assert_eq!(
            WorkbenchKey::pane_vi_search_not_found_dir("?", "err").format_static(Locale::ZhCn),
            "?err (未找到)"
        );
    }
}
