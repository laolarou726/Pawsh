//! Compile-time checked Core Preferences & Settings translation catalog (`core.*` namespace).
//!
//! Covers all built-in Preferences tabs (`Terminal`, `Keybindings`, `Workspace & Window`,
//! `Plugins`, `About & Updates`) plus settings tooltips and absorbed bilingual controls
//! (OpenType ligatures/features, OSC 52 clipboard read policy, multi-line paste safety,
//! and audio bell settings).

#![allow(
    clippy::large_stack_arrays,
    reason = "define_catalog! emits static key tables exceeding 16 KiB once settings keys exceed 512"
)]

pawsh_core::define_catalog! {
    /// Typed Core Preferences & Settings translation keys under namespace `"core"`.
    pub catalog AppSettingsKey (namespace = "core", catalog = "settings") {
        // Preferences modal header subtitles
        SubtitleCoreMode => "subtitle.core_mode" (fn subtitle_core_mode(theme)),
        SubtitleOnePlugin => "subtitle.one_plugin" (fn subtitle_one_plugin(theme)),
        SubtitleManyPlugins => "subtitle.many_plugins" (fn subtitle_many_plugins(theme, count)),
        SubtitlePlugins => "subtitle.plugins" (fn subtitle_plugins(theme, count)),

        // Preferences navigation rail groups & built-in tabs
        PrefsGroupGeneral => "prefs.group.general",
        PrefsGroupAppearance => "prefs.group.appearance",
        PrefsGroupAiAgents => "prefs.group.ai_agents",
        PrefsGroupTools => "prefs.group.tools",
        PrefsGroupWorkflow => "prefs.group.workflow",
        PrefsGroupSshTransfers => "prefs.group.ssh_transfers",
        PrefsGroupProtocols => "prefs.group.protocols",
        PrefsGroupExtensions => "prefs.group.extensions",
        PrefsNavExpandGroup => "prefs.nav.expand_group",
        PrefsNavCollapseGroup => "prefs.nav.collapse_group",
        PrefsLayoutModeLabel => "prefs.layout.label",
        PrefsLayoutModeFlat => "prefs.layout.flat",
        PrefsLayoutModeSubMenu => "prefs.layout.sub_menu",
        PrefsLayoutModeFlatTip => "prefs.layout.flat_tip",
        PrefsLayoutModeSubMenuTip => "prefs.layout.sub_menu_tip",
        PrefsSubMenuBackTip => "prefs.submenu.back_tip" (fn prefs_submenu_back_tip(category)),
        PrefsSubMenuHint => "prefs.submenu.hint",
        PrefsSubMenuStatusOn => "prefs.submenu.status_on",
        PrefsSubMenuStatusOff => "prefs.submenu.status_off",
        PrefsSubMenuInstalledCount => "prefs.submenu.installed_count" (fn prefs_submenu_installed_count(count)),
        TabAbout => "tab.about",
        TabAiMcp => "tab.ai_mcp",
        TabKeybindings => "tab.keybindings",
        TabWorkspace => "tab.workspace",
        TabDescTerminal => "tab.desc.terminal",
        TabDescKeybindings => "tab.desc.keybindings",
        TabDescWorkspace => "tab.desc.workspace",
        TabDescPlugins => "tab.desc.plugins",
        TabDescAbout => "tab.desc.about",
        TabDescAiMcp => "tab.desc.ai_mcp",
        AiMcpFallbackNotice => "ai_mcp.fallback_notice",

        // In-page sub-category filters for multi-section built-in tabs
        TermCatAll => "term.cat.all",
        TermCatGeneral => "term.cat.general",
        TermCatGeneralDesc => "term.cat.general_desc",
        TermCatDisplay => "term.cat.display",
        TermCatDisplayDesc => "term.cat.display_desc",
        TermCatInput => "term.cat.input",
        TermCatInputDesc => "term.cat.input_desc",
        TermCatHistory => "term.cat.history",
        TermCatHistoryDesc => "term.cat.history_desc",
        TermCatSystem => "term.cat.system",
        TermCatSystemDesc => "term.cat.system_desc",
        WsCatAll => "ws.cat.all",
        WsCatInterface => "ws.cat.interface",
        WsCatInterfaceDesc => "ws.cat.interface_desc",
        WsCatWindow => "ws.cat.window",
        WsCatWindowDesc => "ws.cat.window_desc",
        WsCatQuake => "ws.cat.quake",
        WsCatQuakeDesc => "ws.cat.quake_desc",
        WsQuakeDisabledHint => "ws.quake.disabled_hint",
        PluginsSubBuiltinDesc => "plugins.sub.builtin_desc",
        PluginsSubExternalDesc => "plugins.sub.external_desc",
        AboutCatAll => "about.cat.all",
        AboutCatUpdates => "about.cat.updates",
        AboutCatUpdatesDesc => "about.cat.updates_desc",
        AboutCatBackup => "about.cat.backup",
        AboutCatBackupDesc => "about.cat.backup_desc",
        AboutCatInfo => "about.cat.info",

        // Sub-menu Level-1 overview summaries & live row badges
        TermOverviewProfile => "term.overview.profile",
        TermOverviewFont => "term.overview.font",
        TermOverviewScrollback => "term.overview.scrollback",
        TermOverviewShell => "term.overview.shell",
        TermBadgeBellOff => "term.badge.bell_off",
        TermBadgeBellVisual => "term.badge.bell_visual",
        TermBadgeBellSound => "term.badge.bell_sound",
        TermBadgeBellBoth => "term.badge.bell_both",
        TermBadgePasteGuard => "term.badge.paste_guard",
        TermBadgeLogOff => "term.badge.log_off",
        TermBadgeScrollbackK => "term.badge.scrollback_k" (fn term_badge_scrollback_k(lines)),
        TermBadgeShellPrefix => "term.badge.shell_prefix" (fn term_badge_shell_prefix(mode)),
        WsOverviewScale => "ws.overview.scale",
        WsOverviewRestore => "ws.overview.restore",
        WsOverviewQuake => "ws.overview.quake",
        WsOverviewLanguage => "ws.overview.language",
        WsBadgeRestoreOn => "ws.badge.restore_on",
        WsBadgeRestoreOff => "ws.badge.restore_off",
        PluginsOverviewBuiltin => "plugins.overview.builtin",
        PluginsOverviewExternal => "plugins.overview.external",
        PluginsOverviewFaulted => "plugins.overview.faulted" (fn plugins_overview_faulted(count)),
        PluginsOverviewCoreOnly => "plugins.overview.core_only",
        AboutChannelLabel => "about.channel_label",
        AboutChannelAuto => "about.channel_auto" (fn about_channel_auto(channel)),
        AboutChannelManual => "about.channel_manual" (fn about_channel_manual(channel)),
        AboutSchemaBadge => "about.schema_badge" (fn about_schema_badge(version)),
        AboutReleaseDate => "about.release_date" (fn about_release_date(date)),

        // Generic settings action
        ActionApply => "action.apply",

        // Language section
        LanguageSection => "language.section",
        LanguageAutoHint => "language.auto_hint" (fn language_auto_hint(locale)),

        // Default local terminal profile & profile switcher popover
        ProfilesSection => "profiles.section",
        ProfilesPopoverTitle => "profiles.popover_title",
        ProfilesAutoDefault => "profiles.auto_default",
        ProfilesSourceWt => "profiles.source.wt" (fn profiles_source_wt(count)),
        ProfilesSourceSystem => "profiles.source.system" (fn profiles_source_system(count)),
        ProfilesRefresh => "profiles.refresh",
        ProfilesManage => "profiles.manage",
        ProfilesEmpty => "profiles.empty",
        ProfileAppearanceCustomize => "profiles.appearance.customize",
        ProfileAppearanceTitle => "profiles.appearance.title" (fn profile_appearance_title(name)),
        ProfileAppearanceCustomBadge => "profiles.appearance.custom_badge",
        ProfileAppearanceSave => "profiles.appearance.save",
        ProfileAppearanceCancel => "profiles.appearance.cancel",
        ProfileAppearanceBgPickerPrompt => "profiles.appearance.bg_picker_prompt",

        // New local session starting working folder
        WorkingDirSection => "working_dir.section",
        WorkingDirModeLabel => "working_dir.mode.label",
        WorkingDirModeProfileDefault => "working_dir.mode.profile_default",
        WorkingDirModeReuseCurrent => "working_dir.mode.reuse_current",
        WorkingDirModeCustom => "working_dir.mode.custom",
        WorkingDirModeAskEveryTime => "working_dir.mode.ask",
        WorkingDirModeDescProfileDefault => "working_dir.mode.desc.profile_default",
        WorkingDirModeDescReuseCurrent => "working_dir.mode.desc.reuse_current",
        WorkingDirModeDescCustom => "working_dir.mode.desc.custom",
        WorkingDirModeDescAskEveryTime => "working_dir.mode.desc.ask",
        WorkingDirCustomLabel => "working_dir.custom.label",
        WorkingDirCustomPlaceholder => "working_dir.custom.placeholder",
        WorkingDirBrowse => "working_dir.browse",
        WorkingDirReset => "working_dir.reset",
        WorkingDirPickerPrompt => "working_dir.picker_prompt",
        WorkingDirSaved => "working_dir.saved",
        WorkingDirCleared => "working_dir.cleared",
        WorkingDirInvalid => "working_dir.invalid" (fn working_dir_invalid(path)),

        // Automatic shell-integration injection & legacy rc-patch migration
        ShellIntegrationSection => "shell_integration.section",
        ShellIntegrationModeLabel => "shell_integration.mode.label",
        ShellIntegrationModeAuto => "shell_integration.mode.auto",
        ShellIntegrationModeManual => "shell_integration.mode.manual",
        ShellIntegrationModeOff => "shell_integration.mode.off",
        ShellIntegrationModeDescAuto => "shell_integration.mode.desc.auto",
        ShellIntegrationModeDescManual => "shell_integration.mode.desc.manual",
        ShellIntegrationModeDescOff => "shell_integration.mode.desc.off",
        ShellIntegrationLegacyLabel => "shell_integration.legacy.label",
        ShellIntegrationLegacySubtitle => "shell_integration.legacy.subtitle",
        ShellIntegrationScanBtn => "shell_integration.legacy.scan_btn",
        ShellIntegrationRescanBtn => "shell_integration.legacy.rescan_btn",
        ShellIntegrationScanning => "shell_integration.legacy.scanning",
        ShellIntegrationRemoveBtn => "shell_integration.legacy.remove_btn",
        ShellIntegrationRemoving => "shell_integration.legacy.removing",
        ShellIntegrationLegacyNoneFound => "shell_integration.legacy.none_found",
        ShellIntegrationLegacyFoundSummary => "shell_integration.legacy.found_summary" (fn shell_integration_legacy_found_summary(count)),
        ShellIntegrationLegacyMalformedBadge => "shell_integration.legacy.malformed_badge",
        ShellIntegrationLegacyLinesBadge => "shell_integration.legacy.lines_badge" (fn shell_integration_legacy_lines_badge(lines)),
        ShellIntegrationLegacyRemoved => "shell_integration.legacy.removed" (fn shell_integration_legacy_removed(files)),
        ShellIntegrationLegacyError => "shell_integration.legacy.error" (fn shell_integration_legacy_error(path, error)),

        // Font fallback chain, typography & OpenType ligatures/features
        FontSection => "font.section",
        FontInputPlaceholder => "font.input_placeholder",
        FontAdd => "font.add",
        FontGroupIcon => "font.group.icon",
        FontGroupMono => "font.group.mono",
        FontGroupCjk => "font.group.cjk",
        FontSpecimenTitle => "font.specimen.title",
        FontRolePrimary => "font.role.primary",
        FontRoleIcon => "font.role.icon",
        FontRoleCjk => "font.role.cjk",
        FontRoleEmoji => "font.role.emoji",
        FontRoleFallback => "font.role.fallback",
        FontSizeSection => "font.size_section",
        FontLineHeightSection => "font.line_height_section",
        FontTypographySection => "font.typography_section",
        FontLigatures => "font.ligatures",
        FontOpenTypeFeatures => "font.opentype_features",
        FontFeatureCalt => "font.feature.calt",
        FontFeatureLiga => "font.feature.liga",
        FontFeatureSs01 => "font.feature.ss01",
        FontFeatureSs02 => "font.feature.ss02",
        FontFeatureZero => "font.feature.zero",
        FontFeatureCv01 => "font.feature.cv01",
        FontFeatureDlig => "font.feature.dlig",

        // Cursor style & blink + output display
        CursorSection => "cursor.section",
        CursorStyleSection => "cursor.style_section",
        CursorShapeBlock => "cursor.shape.block",
        CursorShapeBeam => "cursor.shape.beam",
        CursorShapeUnderline => "cursor.shape.underline",
        CursorBlinkSection => "cursor.blink_section",
        CursorBlinkRateSection => "cursor.blink_rate_section",
        OutputDisplaySection => "output_display.section",

        // Terminal behavior toggles
        ToggleBoldAsBright => "toggle.bold_as_bright",
        ToggleShowLineTimestamps => "toggle.show_line_timestamps",
        ToggleShowLineTimestampsDesc => "toggle.show_line_timestamps_desc",
        ToggleCopyOnSelect => "toggle.copy_on_select",
        ToggleSmartCtrlC => "toggle.smart_ctrl_c",
        ToggleSmartCtrlCDesc => "toggle.smart_ctrl_c_desc",
        ToggleCtrlVPaste => "toggle.ctrl_v_paste",
        ToggleOsc52Clipboard => "toggle.osc52_clipboard",
        ToggleShowRunningCommandInTitle => "toggle.show_running_command_in_title",

        // Keyboard / macOS Option-as-Alt
        KeyboardSection => "keyboard.section",
        KeyboardOptionAsAltLabel => "keyboard.option_as_alt.label",
        KeyboardOptionAsAltOff => "keyboard.option_as_alt.off",
        KeyboardOptionAsAltLeft => "keyboard.option_as_alt.left",
        KeyboardOptionAsAltRight => "keyboard.option_as_alt.right",
        KeyboardOptionAsAltBoth => "keyboard.option_as_alt.both",
        KeyboardOptionAsAltDescNone => "keyboard.option_as_alt.desc.none",
        KeyboardOptionAsAltDescLeft => "keyboard.option_as_alt.desc.left",
        KeyboardOptionAsAltDescRight => "keyboard.option_as_alt.desc.right",
        KeyboardOptionAsAltDescBoth => "keyboard.option_as_alt.desc.both",
        KeyboardAutoSwitchImeLabel => "keyboard.auto_switch_ime.label",
        KeyboardAutoSwitchImeDesc => "keyboard.auto_switch_ime.desc",

        // Clipboard & mouse + OSC 52 read policy
        ClipboardSection => "clipboard.section",
        ClipboardRightClickLabel => "clipboard.right_click_label",
        ClipboardRightClickContextMenu => "clipboard.right_click.context_menu",
        ClipboardRightClickQuickCopyPaste => "clipboard.right_click.quick_copy_paste",
        ClipboardRightClickPaste => "clipboard.right_click.paste",
        ClipboardMiddleClickLabel => "clipboard.middle_click_label",
        ClipboardMiddleClickOff => "clipboard.middle_click.off",
        ClipboardMiddleClickPaste => "clipboard.middle_click.paste",
        ClipboardMiddleClickContextMenu => "clipboard.middle_click.context_menu",
        ClipboardClickMoveCursorLabel => "clipboard.click_move_cursor_label",
        ClipboardClickMoveCursorOff => "clipboard.click_move_cursor.off",
        ClipboardClickMoveCursorAlt => "clipboard.click_move_cursor.alt_click",
        ClipboardClickMoveCursorOption => "clipboard.click_move_cursor.option_click",
        ClipboardClickMoveCursorClick => "clipboard.click_move_cursor.click",
        ClipboardReadPolicyLabel => "clipboard.read_policy.label",
        ClipboardReadPolicyDisabled => "clipboard.read_policy.disabled",
        ClipboardReadPolicyPrompt => "clipboard.read_policy.prompt",
        ClipboardReadPolicyAllow => "clipboard.read_policy.allow",

        // Multi-line paste safety settings
        PasteSafetySection => "paste_safety.section",
        PasteSafetyConfirmMultiline => "paste_safety.confirm_multiline",
        PasteSafetyThresholdLabel => "paste_safety.threshold_label",
        PasteSafetyLines => "paste_safety.lines" (fn paste_safety_lines(count)),
        PasteSafetySkipBracketed => "paste_safety.skip_bracketed",
        PasteSafetyAlwaysProtected => "paste_safety.always_protected",

        // Bell settings (visual + audio)
        AudioBellSection => "audio_bell.section",
        VisualBellTitle => "bell.visual_bell.title",
        VisualBellSubtitle => "bell.visual_bell.subtitle",
        AudioBellModeLabel => "audio_bell.mode_label",
        AudioBellModeOff => "audio_bell.mode.off",
        AudioBellModeSystem => "audio_bell.mode.system",
        AudioBellModeCustom => "audio_bell.mode.custom",
        AudioBellCustomFile => "audio_bell.custom_file",
        AudioBellPathPlaceholder => "audio_bell.path_placeholder",

        // Window settings
        WindowSection => "window.section",
        WindowCloseBehaviorLabel => "window.close_behavior_label",
        WindowCloseBehaviorConfirm => "window.close_behavior.confirm",
        WindowCloseBehaviorExitNow => "window.close_behavior.exit_now",

        // Scrollback
        ScrollbackSection => "scrollback.section",
        ScrollbackLines => "scrollback.lines" (fn scrollback_lines(count)),

        // Application logging
        LoggingSection => "logging.section",
        LoggingEnabled => "logging.enabled",
        LoggingLevelError => "logging.level.error",
        LoggingLevelWarn => "logging.level.warn",
        LoggingLevelInfo => "logging.level.info",
        LoggingLevelDebug => "logging.level.debug",
        LoggingLevelTrace => "logging.level.trace",
        LoggingDirLabel => "logging.dir_label",
        LoggingDirPlaceholder => "logging.dir_placeholder",
        LoggingDirBrowse => "logging.dir_browse",
        LoggingDirPickerPrompt => "logging.dir_picker_prompt",
        LoggingDirReset => "logging.dir_reset",
        LoggingDirSwitchedLive => "logging.dir_switched_live",
        LoggingDirResetLive => "logging.dir_reset_live",
        LoggingDirInvalid => "logging.dir_invalid" (fn logging_dir_invalid(error)),
        LoggingDirFallbackWarning => "logging.dir_fallback_warning" (fn logging_dir_fallback_warning(path, error)),

        // Setup wizard (OOBE launcher) & quick links
        OobeSection => "oobe.section",
        OobeDesc => "oobe.desc",
        OobeRunBtn => "oobe.run_btn",
        QuickLinkBackupTitle => "quick_link.backup.title",
        QuickLinkBackupDesc => "quick_link.backup.desc",
        QuickLinkBackupBtn => "quick_link.backup.btn",

        // About & Updates tab and notifications
        AboutTagline => "about.tagline",
        AboutInfoSection => "about.info_section",
        AboutWhatsNewSection => "about.whats_new_section",
        AboutFullChangelog => "about.full_changelog",
        AboutReleaseNotesEmpty => "about.release_notes_empty",
        AboutCopyInfo => "about.copy_info",
        AboutVersion => "about.version",
        AboutTarget => "about.target",
        AboutDistribution => "about.distribution",
        AboutPlugins => "about.plugins",
        AboutPluginsActive => "about.plugins_active" (fn about_plugins_active(active, total)),
        AboutPluginsPureCore => "about.plugins_pure_core",
        AboutLicense => "about.license",
        AboutLicenseValue => "about.license_value",
        AboutLinkWebsite => "about.link.website",
        AboutLinkGithub => "about.link.github",
        AboutLinkReleases => "about.link.releases",
        AboutLinkIssues => "about.link.issues",
        UpdatesBadgeAvailable => "updates.badge_available" (fn updates_badge_available(version)),
        UpdatesBadgeReady => "updates.badge_ready",
        UpdatesBadgeInstalling => "updates.badge_installing",
        UpdatesIdleDesc => "updates.idle_desc",
        UpdatesChecking => "updates.checking",
        UpdatesUpToDate => "updates.up_to_date",
        UpdatesLastChecked => "updates.last_checked" (fn updates_last_checked(time)),
        UpdatesCheckNow => "updates.check_now",
        UpdatesAvailableTitle => "updates.available_title" (fn updates_available_title(current, latest)),
        UpdatesPrereleaseBadge => "updates.prerelease_badge",
        UpdatesShaPresent => "updates.sha_present",
        UpdatesShaMissing => "updates.sha_missing",
        UpdatesDownloadBtn => "updates.download_btn",
        UpdatesReleaseNotes => "updates.release_notes",
        UpdatesSkipVersion => "updates.skip_version",
        UpdatesDownloading => "updates.downloading" (fn updates_downloading(version)),
        UpdatesReadyTitle => "updates.ready_title" (fn updates_ready_title(version)),
        UpdatesInstallRestart => "updates.install_restart",
        UpdatesPrepareManual => "updates.prepare_manual",
        UpdatesRevealFile => "updates.reveal_file",
        UpdatesCopyCommand => "updates.copy_command",
        UpdatesInstalling => "updates.installing" (fn updates_installing(version)),
        UpdatesErrorPrefix => "updates.error_prefix" (fn updates_error_prefix(error)),
        UpdatesRetry => "updates.retry",
        UpdatesOpenReleases => "updates.open_releases",
        UpdatesRepoLabel => "updates.repo_label" (fn updates_repo_label(repo)),
        UpdatesAutoCheck => "updates.auto_check",
        UpdatesChannelSection => "updates.channel.section",
        UpdatesChannelStable => "updates.channel.stable",
        UpdatesChannelPrerelease => "updates.channel.prerelease",
        UpdatesIntervalSection => "updates.interval.section",
        UpdatesInterval6h => "updates.interval.6h",
        UpdatesInterval24h => "updates.interval.24h",
        UpdatesInterval168h => "updates.interval.168h",
        UpdatesSkippedHint => "updates.skipped_hint" (fn updates_skipped_hint(version)),
        UpdatesClearSkipped => "updates.clear_skipped",
        UpdatesToastMessage => "updates.toast_message" (fn updates_toast_message(version)),
        UpdatesToastAction => "updates.toast_action",
        UpdatesInstallKindWindowsInstaller => "updates.install_kind.windows_installer",
        UpdatesInstallKindWindowsPortable => "updates.install_kind.windows_portable",
        UpdatesInstallKindMacOsApp => "updates.install_kind.macos_app",
        UpdatesInstallKindLinuxAppImage => "updates.install_kind.linux_appimage",
        UpdatesInstallKindLinuxTarball => "updates.install_kind.linux_tarball",
        UpdatesInstallKindLinuxFlatpak => "updates.install_kind.linux_flatpak",
        UpdatesInstallKindLinuxRpm => "updates.install_kind.linux_rpm",
        UpdatesInstallKindLinuxDeb => "updates.install_kind.linux_deb",
        UpdatesInstallKindLinuxAur => "updates.install_kind.linux_aur",
        UpdatesInstallKindLinuxNix => "updates.install_kind.linux_nix",
        UpdatesPkgManagedBadge => "updates.pkg_managed.badge",
        UpdatesInstallKindDevelopment => "updates.install_kind.development",
        UpdatesInstallKindManual => "updates.install_kind.manual",

        // Plugins tab
        PluginsSection => "plugins.section",
        PluginsSummaryCoreOnly => "plugins.summary.core_only" (fn plugins_summary_core_only(total)),
        PluginsSummaryActive => "plugins.summary.active" (fn plugins_summary_active(active, total)),
        PluginsPureCoreTitle => "plugins.pure_core.title",
        PluginsPureCoreDesc => "plugins.pure_core.desc",
        PluginsErrorPrefix => "plugins.error_prefix" (fn plugins_error_prefix(reason)),
        PluginsCapTransport => "plugins.cap.transport",
        PluginsCapLayout => "plugins.cap.layout",
        PluginsCapSidebar => "plugins.cap.sidebar",
        PluginsCapStatusBar => "plugins.cap.status_bar",
        PluginsCapOverlay => "plugins.cap.overlay",
        PluginsCapThemes => "plugins.cap.themes",
        PluginsCapWindowFx => "plugins.cap.window_fx",
        PluginsCapMotion => "plugins.cap.motion",
        PluginsCapSettings => "plugins.cap.settings",
        PluginsCapTerminalBar => "plugins.cap.terminal_bar",
        PluginsCapPaneOverlay => "plugins.cap.pane_overlay",
        PluginsCapWorkspaceView => "plugins.cap.workspace_view",
        PluginsCapHighlighter => "plugins.cap.highlighter",
        PluginsCapEnvIsolation => "plugins.cap.env_isolation",
        PluginsCapFileDrop => "plugins.cap.file_drop",
        PluginsCapServices => "plugins.cap.services",
        PluginsCatTransport => "plugins.cat.transport",
        PluginsCatLayout => "plugins.cat.layout",
        PluginsCatAppearance => "plugins.cat.appearance",
        PluginsCatChrome => "plugins.cat.chrome",
        PluginsCatNavigation => "plugins.cat.navigation",
        PluginsCatUtility => "plugins.cat.utility",
        PluginsSearchPlaceholder => "plugins.search_placeholder",
        PluginsClearSearch => "plugins.clear_search",
        PluginsFilterAll => "plugins.filter.all",
        PluginsGroupAppearance => "plugins.group.appearance",
        PluginsGroupProductivity => "plugins.group.productivity",
        PluginsGroupRemote => "plugins.group.remote",
        PluginsGroupWorkspace => "plugins.group.workspace",
        PluginsGroupCount => "plugins.group.count" (fn plugins_group_count(active, total)),
        PluginsNoMatches => "plugins.no_matches",
        PluginsNoMatchesDesc => "plugins.no_matches_desc",
        PluginsResetFilters => "plugins.reset_filters",

        // Settings icon-button tooltips
        TooltipClose => "tooltip.close",
        TooltipFontMoveUp => "tooltip.font_move_up",
        TooltipFontMoveDown => "tooltip.font_move_down",
        TooltipFontRemove => "tooltip.font_remove",
        TooltipDecrease => "tooltip.decrease",
        TooltipIncrease => "tooltip.increase",
        TooltipClear => "tooltip.clear",

        // Keybindings editor
        KeybindingsSection => "keybindings.section",
        KeybindingsResetAll => "keybindings.reset_all",
        KeybindingsConflictBanner => "keybindings.conflict_banner" (fn keybindings_conflict_banner(count)),
        KeybindingsSearchPlaceholder => "keybindings.search_placeholder",
        KeybindingsClearSearch => "keybindings.clear_search",
        KeybindingsFilterAll => "keybindings.filter.all",
        KeybindingsFilterCustomized => "keybindings.filter.customized",
        KeybindingsFilterConflicts => "keybindings.filter.conflicts",
        KeybindingsRecordingTitle => "keybindings.recording_title",
        KeybindingsRecordingHint => "keybindings.recording_hint" (fn keybindings_recording_hint(action)),
        KeybindingsPressKeys => "keybindings.press_keys",
        KeybindingsRecord => "keybindings.record",
        KeybindingsCancelRecord => "keybindings.cancel_record",
        KeybindingsUnbind => "keybindings.unbind",
        KeybindingsUnboundLabel => "keybindings.unbound_label",
        KeybindingsReset => "keybindings.reset",
        KeybindingsBadgeConflict => "keybindings.badge.conflict",
        KeybindingsBadgeCustom => "keybindings.badge.custom",
        KeybindingsBadgeUnbound => "keybindings.badge.unbound",
        KeybindingsEmpty => "keybindings.empty",

        // Workspace & Window settings tab
        // Workspace & Window tab
        WorkspaceSectionUiScale => "workspace.section.ui_scale",
        WorkspaceUiScaleTitle => "workspace.ui_scale.title",
        WorkspaceUiScaleDesc => "workspace.ui_scale.desc",
        WorkspaceUiScaleReset => "workspace.ui_scale.reset",
        WorkspaceUiDensityTitle => "workspace.ui_density.title",
        WorkspaceUiDensityDesc => "workspace.ui_density.desc",
        WorkspaceUiDensityComfortable => "workspace.ui_density.comfortable",
        WorkspaceUiDensityCompact => "workspace.ui_density.compact",
        WorkspaceSettingsLayoutTitle => "workspace.settings_layout.title",
        WorkspaceSettingsLayoutDesc => "workspace.settings_layout.desc",
        WorkspaceSectionTitlebarButtons => "workspace.section.titlebar_buttons",
        WorkspaceTitlebarButtonsSearchTitle => "workspace.titlebar_buttons.search_title",
        WorkspaceTitlebarButtonsLeftTitle => "workspace.titlebar_buttons.left_title",
        WorkspaceTitlebarButtonsRightTitle => "workspace.titlebar_buttons.right_title",
        WorkspaceTitlebarButtonsDesc => "workspace.titlebar_buttons.desc",
        WorkspaceTitlebarButtonsShowAll => "workspace.titlebar_buttons.show_all",
        WorkspaceTitlebarButtonHideTip => "workspace.titlebar_buttons.hide_tip",
        WorkspaceTitlebarButtonShowTip => "workspace.titlebar_buttons.show_tip",
        WorkspaceSectionSession => "workspace.section.session",
        WorkspaceRestoreTitle => "workspace.restore.title",
        WorkspaceRestoreBoundsTitle => "workspace.restore_bounds.title",
        WorkspaceClosedHistoryTitle => "workspace.closed_history.title",
        WorkspaceSectionStartupSize => "workspace.section.startup_size",
        WorkspaceStartupSizeModeLabel => "workspace.startup_size.mode_label",
        WorkspaceStartupSizeModeRemember => "workspace.startup_size.mode.remember",
        WorkspaceStartupSizeModeCustom => "workspace.startup_size.mode.custom",
        WorkspaceStartupSizeModeMaximized => "workspace.startup_size.mode.maximized",
        WorkspaceStartupSizeDimensionsLabel => "workspace.startup_size.dimensions_label",
        WorkspaceStartupSizeWidthPlaceholder => "workspace.startup_size.width_placeholder",
        WorkspaceStartupSizeHeightPlaceholder => "workspace.startup_size.height_placeholder",
        WorkspaceStartupSizeUseCurrent => "workspace.startup_size.use_current",
        WorkspaceStartupSizeApplyNow => "workspace.startup_size.apply_now",
        WorkspaceStartupSizeReset => "workspace.startup_size.reset",
        WorkspaceStartupSizeMemorized => "workspace.startup_size.memorized" (fn workspace_startup_size_memorized(width, height)),
        WorkspaceStartupSizeMemorizedMax => "workspace.startup_size.memorized_max" (fn workspace_startup_size_memorized_max(width, height)),
        WorkspaceStartupSizeNotMemorized => "workspace.startup_size.not_memorized",
        WorkspaceStartupSizeCurrent => "workspace.startup_size.current" (fn workspace_startup_size_current(width, height)),
        WorkspaceSectionWindow => "workspace.section.window",
        WorkspaceActiveSessionsDisplayTitle => "workspace.active_sessions_display.title",
        WorkspaceActiveSessionsTopTab => "workspace.active_sessions_display.top_tab",
        WorkspaceActiveSessionsLeftList => "workspace.active_sessions_display.left_list",
        WorkspaceActiveSessionsBoth => "workspace.active_sessions_display.both",
        WorkspaceAlwaysOnTopTitle => "workspace.always_on_top.title",
        WorkspaceMinimizeToTrayTitle => "workspace.minimize_to_tray.title",
        WorkspaceSectionQuake => "workspace.section.quake",
        WorkspaceQuakeEnabledTitle => "workspace.quake.enabled.title",
        WorkspaceQuakeEnabledSubtitle => "workspace.quake.enabled.subtitle",
        WorkspaceQuakeEdgeLabel => "workspace.quake.edge.label",
        WorkspaceQuakeEdgeTop => "workspace.quake.edge.top",
        WorkspaceQuakeEdgeBottom => "workspace.quake.edge.bottom",
        WorkspaceQuakeEdgeLeft => "workspace.quake.edge.left",
        WorkspaceQuakeEdgeRight => "workspace.quake.edge.right",
        WorkspaceQuakeHeightLabel => "workspace.quake.height.label",
        WorkspaceQuakeWidthLabel => "workspace.quake.width.label",
        WorkspaceQuakeMarginLabel => "workspace.quake.margin.label",
        WorkspaceQuakeMonitorLabel => "workspace.quake.monitor.label",
        WorkspaceQuakeMonitorActive => "workspace.quake.monitor.active",
        WorkspaceQuakeMonitorPrimary => "workspace.quake.monitor.primary",
        WorkspaceQuakeMonitorCustom => "workspace.quake.monitor.custom",
        WorkspaceQuakeHideOnBlurTitle => "workspace.quake.hide_on_blur.title",
        WorkspaceQuakeHideDockIconTitle => "workspace.quake.hide_dock_icon.title",
        WorkspaceQuakeHideDockIconDesc => "workspace.quake.hide_dock_icon.desc",
        WorkspaceSectionMcpServer => "workspace.section.mcp_server",
        WorkspaceMcpServerEnabledTitle => "workspace.mcp_server.enabled.title",
        WorkspaceMcpServerEnabledDesc => "workspace.mcp_server.enabled.desc",
        WorkspaceSectionQuakeLayout => "workspace.section.quake_layout",
        WorkspaceQuakePresetLabel => "workspace.quake.preset.label",
        WorkspaceQuakePresetStandard => "workspace.quake.preset.standard",
        WorkspaceQuakePresetBottomTabs => "workspace.quake.preset.bottom_tabs",
        WorkspaceQuakePresetMinimal => "workspace.quake.preset.minimal",
        WorkspaceQuakePresetZen => "workspace.quake.preset.zen",
        WorkspaceQuakeSwapBarsTitle => "workspace.quake.swap_bars.title",
        WorkspaceQuakeCompactBarsTitle => "workspace.quake.compact_bars.title",
        WorkspaceQuakeTabBarLabel => "workspace.quake.tab_bar.label",
        WorkspaceQuakeTabBarAlways => "workspace.quake.tab_bar.always",
        WorkspaceQuakeTabBarMulti => "workspace.quake.tab_bar.multi",
        WorkspaceQuakeTabBarHidden => "workspace.quake.tab_bar.hidden",
        WorkspaceQuakeStatusBarLabel => "workspace.quake.status_bar.label",
        WorkspaceQuakeStatusBarFull => "workspace.quake.status_bar.full",
        WorkspaceQuakeStatusBarMinimal => "workspace.quake.status_bar.minimal",
        WorkspaceQuakeStatusBarHidden => "workspace.quake.status_bar.hidden",
        WorkspaceQuakeHideWinControlsTitle => "workspace.quake.hide_window_controls.title",
        WorkspaceQuakeHideToolbarTitle => "workspace.quake.hide_toolbar_actions.title",
        WorkspaceQuakeHideSidebarsTitle => "workspace.quake.hide_sidebars.title",
        WorkspaceQuakeHideAccessoryBarsTitle => "workspace.quake.hide_accessory_bars.title",

        // Global Preferences search
        SettingsSearchPlaceholder => "prefs.search.placeholder",
        SettingsSearchClear => "prefs.search.clear",
        SettingsSearchResultsTab => "prefs.search.results_tab",
        SettingsSearchResultsHeading => "prefs.search.results_heading" (fn settings_search_results_heading(count, query)),
        SettingsSearchTruncatedHint => "prefs.search.truncated_hint" (fn settings_search_truncated_hint(shown, total)),
        SettingsSearchEmptyTitle => "prefs.search.empty.title",
        SettingsSearchEmptyDesc => "prefs.search.empty.desc",
        SettingsSearchResetBtn => "prefs.search.reset_btn",
        SettingsSearchScopeAll => "prefs.search.scope.all",
        SettingsSearchScopeSettings => "prefs.search.scope.settings",
        SettingsSearchScopeKeybindings => "prefs.search.scope.keybindings",
        SettingsSearchScopePlugins => "prefs.search.scope.plugins",
        SettingsSearchBackToResults => "prefs.search.back_to_results",
        SettingsSearchMatchedPrefix => "prefs.search.matched_prefix",
        SettingsSearchPluginActive => "prefs.search.plugin_active",
        SettingsSearchPluginInactive => "prefs.search.plugin_inactive",
        SettingsSearchOpenHint => "prefs.search.open_hint",
        SettingsSearchMatchedSection => "prefs.search.matched_section" (fn settings_search_matched_section(title)),
        SettingsSearchDismissHighlight => "prefs.search.dismiss_highlight",
        SettingsSearchKbdHint => "prefs.search.kbd_hint",

        // Core Terminal -> Command History & Ghost Text settings (P2.4)
        HistorySection => "history.section",
        HistoryEnabledTitle => "history.enabled.title",
        HistoryEnabledSubtitle => "history.enabled.subtitle",
        HistoryGhostTextTitle => "history.ghost_text.title",
        HistoryGhostTextSubtitle => "history.ghost_text.subtitle",
        HistoryCtrlRModeTitle => "history.ctrl_r_mode.title",
        HistoryCtrlRModeSubtitle => "history.ctrl_r_mode.subtitle",
        HistoryCtrlRModeIntercept => "history.ctrl_r_mode.intercept",
        HistoryCtrlRModeOff => "history.ctrl_r_mode.off",
        HistoryIgnoreSpaceTitle => "history.ignore_space.title",
        HistoryIgnoreSpaceSubtitle => "history.ignore_space.subtitle",
        HistoryMaxEntriesTitle => "history.max_entries.title",
        HistoryMaxEntriesSubtitle => "history.max_entries.subtitle",
        HistoryExcludeTitle => "history.exclude.title",
        HistoryExcludeSubtitle => "history.exclude.subtitle",
        HistoryExcludePlaceholder => "history.exclude.placeholder",
        HistoryExcludeAdd => "history.exclude.add",
        HistoryClearTitle => "history.clear.title",
        HistoryClearSubtitle => "history.clear.subtitle" (fn history_clear_subtitle(count)),
        HistoryClearButton => "history.clear.button",

        // Terminal Emulation, Selection & Readability (P2.5)
        EmulationSection => "terminal.emulation.section",
        TerminalTermTitle => "terminal.emulation.term.title",
        TerminalTermDesc => "terminal.emulation.term.desc",
        TerminalTermPlaceholder => "terminal.emulation.term.placeholder",
        WordSeparatorsTitle => "terminal.emulation.word_separators.title",
        WordSeparatorsDesc => "terminal.emulation.word_separators.desc",
        WordSeparatorsReset => "terminal.emulation.word_separators.reset",
        AmbiguousWidthTitle => "terminal.emulation.ambiguous_width.title",
        AmbiguousWidthDesc => "terminal.emulation.ambiguous_width.desc",
        AmbiguousWidthNarrow => "terminal.emulation.ambiguous_width.narrow",
        AmbiguousWidthWide => "terminal.emulation.ambiguous_width.wide",
        MinimumContrastTitle => "terminal.emulation.minimum_contrast.title",
        MinimumContrastDesc => "terminal.emulation.minimum_contrast.desc",
        MinimumContrastOff => "terminal.emulation.minimum_contrast.off",
        MinimumContrastAa => "terminal.emulation.minimum_contrast.aa",
        MinimumContrastAaa => "terminal.emulation.minimum_contrast.aaa",
        ExperimentalBidiTitle => "terminal.emulation.experimental_bidi.title",
        ExperimentalBidiDesc => "terminal.emulation.experimental_bidi.desc",

        // Workspace Scrollback Persistence (P2.5)
        WorkspacePersistScrollbackTitle => "workspace.persist_scrollback.title",
        WorkspacePersistScrollbackDesc => "workspace.persist_scrollback.desc",
        WorkspaceScrollbackMaxLinesTitle => "workspace.scrollback_max_lines.title",
        WorkspaceEncryptScrollbackTitle => "workspace.encrypt_scrollback.title",
        WorkspaceEncryptScrollbackDesc => "workspace.encrypt_scrollback.desc",

        // Workspace Side Panel Positions (Left / Right) (P5.7)
        WorkspaceSectionPanelPositions => "workspace.section.panel_positions",
        WorkspacePanelPositionsSearchTitle => "workspace.panel_positions.search_title",
        WorkspacePanelPositionsDesc => "workspace.panel_positions.desc",
        WorkspacePanelPositionsReset => "workspace.panel_positions.reset",
        WorkspacePanelPositionsEmpty => "workspace.panel_positions.empty",
        WorkspacePanelDockLeft => "workspace.panel_positions.left",
        WorkspacePanelDockRight => "workspace.panel_positions.right",

        // About / Advanced: Settings Export, Import Preview Diff, and Reset All Settings (P6.4)
        AboutSettingsBundleSection => "about.settings_bundle.section",
        AboutSettingsBundleTitle => "about.settings_bundle.title",
        AboutSettingsBundleDesc => "about.settings_bundle.desc",
        AboutSettingsBundleExport => "about.settings_bundle.export",
        AboutSettingsBundleImport => "about.settings_bundle.import",
        AboutSettingsBundleReset => "about.settings_bundle.reset",
        AboutSettingsBundleImportModalTitle => "about.settings_bundle.import_modal.title",
        AboutSettingsBundleImportModalMeta => "about.settings_bundle.import_modal.meta" (fn about_settings_bundle_import_modal_meta(version, exported_at)),
        AboutSettingsBundleImportModalFilesHeading => "about.settings_bundle.import_modal.files_heading",
        AboutSettingsBundleImportModalChangesHeading => "about.settings_bundle.import_modal.changes_heading",
        AboutSettingsBundleImportModalNoChanges => "about.settings_bundle.import_modal.no_changes",
        AboutSettingsBundleImportModalBackupNote => "about.settings_bundle.import_modal.backup_note",
        AboutSettingsBundleImportModalApply => "about.settings_bundle.import_modal.apply",
        AboutSettingsBundleImportModalFileAdded => "about.settings_bundle.import_modal.file_added",
        AboutSettingsBundleImportModalFileModified => "about.settings_bundle.import_modal.file_modified",
        AboutSettingsBundleImportModalFileUnchanged => "about.settings_bundle.import_modal.file_unchanged",
        AboutSettingsBundleImportModalDiffAdded => "about.settings_bundle.import_modal.diff_added",
        AboutSettingsBundleImportModalDiffChanged => "about.settings_bundle.import_modal.diff_changed",
        AboutSettingsBundleImportModalDiffRemoved => "about.settings_bundle.import_modal.diff_removed",
        AboutSettingsBundleImportWarningUnknown => "about.settings_bundle.import_modal.warn_unknown" (fn about_settings_bundle_import_warning_unknown(count, keys)),
        AboutSettingsBundleImportWarningMigration => "about.settings_bundle.import_modal.warn_migration" (fn about_settings_bundle_import_warning_migration(from_ver, to_ver)),
        AboutSettingsBundleImportWarningFuture => "about.settings_bundle.import_modal.warn_future" (fn about_settings_bundle_import_warning_future(file_ver, supported_ver)),
        AboutSettingsBundleImportWarningRedacted => "about.settings_bundle.import_modal.warn_redacted" (fn about_settings_bundle_import_warning_redacted(count)),
        AboutSettingsBundleResetModalTitle => "about.settings_bundle.reset_modal.title",
        AboutSettingsBundleResetModalBody => "about.settings_bundle.reset_modal.body",
        AboutSettingsBundleResetModalConfirm => "about.settings_bundle.reset_modal.confirm",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::Locale;

    #[test]
    fn app_settings_catalog_is_valid_and_pluralizes_cleanly() {
        pawsh_core::assert_catalog_valid!(AppSettingsKey);
        assert_eq!(
            AppSettingsKey::keybindings_conflict_banner(1usize).format_static(Locale::En),
            "1 shortcut conflict"
        );
        assert_eq!(
            AppSettingsKey::keybindings_conflict_banner(3usize).format_static(Locale::En),
            "3 shortcut conflicts"
        );
        assert_eq!(
            AppSettingsKey::keybindings_conflict_banner(3usize).format_static(Locale::ZhCn),
            "3 处快捷键冲突"
        );
        assert_eq!(
            AppSettingsKey::subtitle_plugins("Obsidian", 0usize).format_static(Locale::En),
            "Obsidian · Core Mode"
        );
        assert_eq!(
            AppSettingsKey::subtitle_plugins("Obsidian", 1usize).format_static(Locale::En),
            "Obsidian · 1 plugin active"
        );
        assert_eq!(
            AppSettingsKey::subtitle_plugins("Obsidian", 5usize).format_static(Locale::ZhCn),
            "Obsidian · 已启用 5 个插件"
        );
        assert_eq!(
            AppSettingsKey::paste_safety_lines(1usize).format_static(Locale::En),
            "1 line"
        );
        assert_eq!(
            AppSettingsKey::paste_safety_lines(5usize).format_static(Locale::ZhCn),
            "5 行"
        );
        assert_eq!(
            AppSettingsKey::LoggingDirBrowse.resolve(Locale::En),
            "Browse…"
        );
        assert_eq!(
            AppSettingsKey::LoggingDirBrowse.resolve(Locale::ZhCn),
            "浏览…"
        );
        assert_eq!(
            AppSettingsKey::LoggingDirReset.resolve(Locale::En),
            "Reset to Default"
        );
        assert_eq!(
            AppSettingsKey::LoggingDirReset.resolve(Locale::ZhCn),
            "恢复默认"
        );
        assert!(
            AppSettingsKey::logging_dir_invalid("permission denied")
                .format_static(Locale::En)
                .contains("permission denied")
        );
        assert!(
            AppSettingsKey::logging_dir_fallback_warning("/bad/logs", "not found")
                .format_static(Locale::ZhCn)
                .contains("/bad/logs")
        );
        assert_eq!(
            AppSettingsKey::KeyboardSection.resolve(Locale::En),
            "KEYBOARD"
        );
        assert_eq!(
            AppSettingsKey::KeyboardSection.resolve(Locale::ZhCn),
            "键盘"
        );
        assert_eq!(
            AppSettingsKey::KeyboardOptionAsAltLeft.resolve(Locale::ZhCn),
            "左 Option"
        );
        assert_eq!(
            AppSettingsKey::WorkspaceQuakeHideDockIconTitle.resolve(Locale::En),
            "Hide Dock Icon"
        );
        assert_eq!(
            AppSettingsKey::WorkspaceQuakeHideDockIconTitle.resolve(Locale::ZhCn),
            "隐藏程序坞图标"
        );
    }
}
