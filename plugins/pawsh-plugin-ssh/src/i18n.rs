//! English (`en`) and Simplified Chinese (`zh-CN`) compile-time typed translation catalogs
//! for `pawsh.ssh`.

use pawsh_core::{FormattedMessage, TranslationBundle, define_catalog};

define_catalog! {
    /// Typed translation keys for `"pawsh.ssh"` (`ssh.*`).
    pub catalog SshKey (namespace = "ssh", catalog = "ssh") {
        // Settings tab
        SettingsTabLabel => "settings.tab_label",
        SettingsSecVault => "settings.sec_vault",
        SettingsSecPolicy => "settings.sec_policy",
        SettingsSecAgents => "settings.sec_agents",
        SettingsSecReconnect => "settings.sec_reconnect",
        SettingsBadgeUnavailable => "settings.badge_unavailable",
        SettingsBadgeActive => "settings.badge_active",
        SettingsBadgeDpapiOnly => "settings.badge_dpapi_only",
        SettingsBadgeAvailable => "settings.badge_available",
        SettingsUseSystemStoreTitle => "settings.use_system_store_title",
        SettingsSaveByDefaultTitle => "settings.save_by_default_title",
        SettingsVerifyWindowsTitle => "settings.verify_windows_title",
        SettingsVerifyWindowsDesc => "settings.verify_windows_desc",
        SettingsVerifyOtherTitle => "settings.verify_other_title",
        SettingsVerifyOtherDesc => "settings.verify_other_desc",
        SettingsAgentsHeading => "settings.agents_heading",
        SettingsAgentsEmpty => "settings.agents_empty",
        SettingsReconnectEnableTitle => "settings.reconnect_enable_title",
        SettingsReconnectWakeTitle => "settings.reconnect_wake_title",
        SettingsReconnectNetTitle => "settings.reconnect_net_title",
        SettingsReconnectAttemptsTitle => "settings.reconnect_attempts_title",
        SettingsReconnectUnlimited => "settings.reconnect_unlimited",
        SettingsSecLatency => "settings.sec_latency",
        SettingsLatencyEnableTitle => "settings.latency_enable_title",
        SettingsLatencyTabTitle => "settings.latency_tab_title",
        SettingsLatencyTabDesc => "settings.latency_tab_desc",
        SettingsLatencyIntervalTitle => "settings.latency_interval_title",
        LatencyBadgeTimeout => "latency.badge_timeout",
        LatencyTooltipStats => "latency.tooltip_stats" (fn latency_tooltip_stats(last, avg, min, max)),
        LatencyTooltipTimeout => "latency.tooltip_timeout",
        TooltipMoveToFolder => "tooltip.move_to_folder",
        MoveFolderTitle => "folders.move_title",
        MoveFolderSubtitle => "folders.move_subtitle" (fn move_folder_subtitle(host)),
        MoveFolderPlaceholder => "folders.move_placeholder",
        MoveFolderDestinationLabel => "folders.move_destination",
        MoveFolderRootOption => "folders.move_root_option",
        MoveFolderConfirm => "folders.move_confirm",
        MoveFolderKeyboardHint => "folders.move_keyboard_hint",
        SettingsSecSync => "settings.sec_sync",
        SettingsSyncEnableTitle => "settings.sync_enable_title",
        SettingsSyncEnableDesc => "settings.sync_enable_desc",
        SettingsSyncWatchTitle => "settings.sync_watch_title",
        SettingsSyncNewHostsTitle => "settings.sync_new_hosts_title",
        SettingsSyncNow => "settings.sync_now",
        SettingsSyncPushAll => "settings.sync_push_all",
        SettingsSyncStatusDisabled => "settings.sync_status_disabled",
        SettingsSyncStatusError => "settings.sync_status_error",
        SettingsSyncCounts => "settings.sync_counts" (fn sync_counts(files, synced, imported)),
        SettingsTabDesc => "settings.tab_desc",
        SubCredentialsTitle => "sub.credentials_title",
        SubCredentialsDesc => "sub.credentials_desc",
        SubConfigSyncTitle => "sub.config_sync_title",
        SubConfigSyncDesc => "sub.config_sync_desc",
        SubConnectionTitle => "sub.connection_title",
        SubConnectionDesc => "sub.connection_desc",
        SettingsAgentsCount => "settings.agents_count" (fn settings_agents_count(count)),
        SettingsHostsCount => "settings.hosts_count" (fn settings_hosts_count(count)),
        SettingsOverviewReconnectOn => "settings.overview_reconnect_on",
        SettingsOverviewReconnectOff => "settings.overview_reconnect_off",
        SettingsOverviewLatencyOn => "settings.overview_latency_on" (fn settings_overview_latency_on(secs)),
        SettingsOverviewLatencyOff => "settings.overview_latency_off",

        // Sidebar & tooltips
        SidebarFilterPlaceholder => "sidebar.filter_placeholder",
        SidebarActiveSessions => "sidebar.active_sessions",
        SidebarSavedHosts => "sidebar.saved_hosts",
        SidebarSshConfig => "sidebar.ssh_config",
        SidebarSyncBadge => "sidebar.sync_badge",
        TooltipToggleSidebar => "tooltip.toggle_sidebar",
        TitlebarSidebarLabel => "titlebar.sidebar_label",
        TooltipAddHost => "tooltip.add_host",
        TooltipKeyManager => "tooltip.key_manager",
        TooltipImportHosts => "tooltip.import_hosts",
        TooltipReloadConfig => "tooltip.reload_config",
        TooltipSyncConfig => "tooltip.sync_config",
        TooltipOpenSftp => "tooltip.open_sftp",
        TooltipOpenTunnels => "tooltip.open_tunnels",
        TooltipCloseSession => "tooltip.close_session",
        TooltipNewLocalTab => "tooltip.new_local_tab",
        TooltipConnectSplit => "tooltip.connect_split",
        TooltipEditHost => "tooltip.edit_host",
        TooltipCloneHost => "tooltip.clone_host",
        TooltipDeleteHost => "tooltip.delete_host",
        TooltipFavoriteAdd => "tooltip.favorite_add",
        TooltipFavoriteRemove => "tooltip.favorite_remove",
        TooltipRefreshVault => "tooltip.refresh_vault",
        TooltipRefreshAgents => "tooltip.refresh_agents",
        TooltipClose => "tooltip.close",
        TooltipClear => "tooltip.clear",
        TooltipShowSecret => "tooltip.show_secret",
        TooltipHideSecret => "tooltip.hide_secret",
        SidebarSyncedChip => "sidebar.synced_chip",
        SidebarSyncErrorPrefix => "sidebar.sync_error_prefix" (fn sync_error_prefix(error)),
        SidebarEmptyTitle => "sidebar.empty_title",
        SidebarEmptySubtitle => "sidebar.empty_subtitle",
        SidebarAddHost => "sidebar.add_host",
        SidebarImportHosts => "sidebar.import_hosts",
        SidebarKeyManager => "sidebar.key_manager",
        SidebarNoMatches => "sidebar.no_matches" (fn no_matches(query)),
        SidebarConnectTo => "sidebar.connect_to" (fn connect_to(target)),
        SidebarQuickSftp => "sidebar.quick_sftp",
        SidebarQuickTunnels => "sidebar.quick_tunnels",
        SidebarFilterConnectionsPlaceholder => "sidebar.filter_connections_placeholder",
        TooltipNewConnection => "tooltip.new_connection",
        MenuNewConnectionTitle => "menu.new_connection_title",
        MenuNewSsh => "menu.new_ssh",
        MenuNewSshDesc => "menu.new_ssh_desc",
        SidebarFilterAll => "sidebar.filter_all",
        SidebarFilterAllConnections => "sidebar.filter_all_connections",
        SidebarFilterClear => "sidebar.filter_clear",
        TooltipFilterConnections => "tooltip.filter_connections",
        TooltipFilterActive => "tooltip.filter_active" (fn tooltip_filter_active(name)),
        MenuFilterConnectionsTitle => "menu.filter_connections_title",
        SidebarTypeSsh => "sidebar.type_ssh",
        SidebarSshSectionTitle => "sidebar.ssh_section_title",
        TooltipRefreshConnections => "tooltip.refresh_connections",
        TooltipNewOfType => "tooltip.new_of_type" (fn tooltip_new_of_type(name)),
        TooltipManageConnections => "tooltip.manage_connections",
        SidebarProviderEmptyTitle => "sidebar.provider_empty_title" (fn provider_empty_title(name)),
        SidebarProviderEmptyAction => "sidebar.provider_empty_action" (fn provider_empty_action(name)),
        SidebarConnectionsEmptyTitle => "sidebar.connections_empty_title",
        SidebarNewConnectionBtn => "sidebar.new_connection_btn",

        // Host Editor modal
        EditorTitleNew => "editor.title_new",
        EditorTitleEdit => "editor.title_edit",
        EditorFieldName => "editor.field_name",
        EditorPlaceholderName => "editor.placeholder_name",
        EditorFieldHostname => "editor.field_hostname",
        EditorPlaceholderHostname => "editor.placeholder_hostname",
        EditorFieldPort => "editor.field_port",
        EditorFieldUsername => "editor.field_username",
        EditorFieldGroup => "editor.field_group",
        EditorPlaceholderGroup => "editor.placeholder_group",
        EditorSectionAuth => "editor.section_auth",
        EditorAuthPrivateKey => "editor.auth_private_key",
        EditorAuthAgent => "editor.auth_agent",
        EditorAuthPassword => "editor.auth_password",
        EditorAuthHardwareKey => "editor.auth_hardware_key",
        EditorFieldIdentityFile => "editor.field_identity_file",
        EditorFieldKeyPassphrase => "editor.field_key_passphrase",
        EditorPlaceholderReplacePassphrase => "editor.placeholder_replace_passphrase",
        EditorPlaceholderPassphrase => "editor.placeholder_passphrase",
        EditorHintPassphrase => "editor.hint_passphrase" (fn hint_passphrase(vault)),
        EditorClearPassphraseBanner => "editor.clear_passphrase_banner",
        EditorFieldPassword => "editor.field_password",
        EditorPlaceholderReplacePassword => "editor.placeholder_replace_password",
        EditorPlaceholderPassword => "editor.placeholder_password",
        EditorHintPassword => "editor.hint_password" (fn hint_password(vault)),
        EditorClearPasswordBanner => "editor.clear_password_banner",
        EditorFieldSkPath => "editor.field_sk_path",
        EditorPlaceholderSkPath => "editor.placeholder_sk_path",
        EditorSkResidentToggle => "editor.sk_resident_toggle",
        EditorSectionAgent => "editor.section_agent",
        EditorAgentAuto => "editor.agent_auto",
        EditorAgentSystem => "editor.agent_system",
        EditorAgentOnePassword => "editor.agent_1password",
        EditorAgentCustom => "editor.agent_custom",
        EditorAgentDisabled => "editor.agent_disabled",
        EditorFieldCustomAgent => "editor.field_custom_agent",
        EditorPlaceholderCustomAgent => "editor.placeholder_custom_agent",
        EditorSectionRouting => "editor.section_routing",
        EditorFieldJumpHost => "editor.field_jump_host",
        EditorPlaceholderJumpHost => "editor.placeholder_jump_host",
        EditorFieldProxyCommand => "editor.field_proxy_command",
        EditorPlaceholderProxyCommand => "editor.placeholder_proxy_command",
        EditorSectionOpenssh => "editor.section_openssh",
        EditorFieldCertificateFiles => "editor.field_certificate_files",
        EditorPlaceholderCertificateFiles => "editor.placeholder_certificate_files",
        EditorForwardAgentToggle => "editor.forward_agent_toggle",
        EditorForwardX11Toggle => "editor.forward_x11_toggle",
        EditorForwardX11TrustedToggle => "editor.forward_x11_trusted_toggle",
        EditorGssapiAuthToggle => "editor.gssapi_auth_toggle",
        EditorGssapiDelegateToggle => "editor.gssapi_delegate_toggle",
        EditorLegacyCompatToggle => "editor.legacy_compat_toggle",
        EditorLegacyCompatDesc => "editor.legacy_compat_desc",
        BadgeLegacy => "badge.legacy",
        TooltipLegacyBadge => "tooltip.legacy_badge",
        BannerLegacyCrypto => "banner.legacy_crypto" (fn banner_legacy_crypto(host)),
        EditorSectionTotp => "editor.section_totp",
        EditorTotpEnableToggle => "editor.totp_enable_toggle",
        EditorFieldTotpSecret => "editor.field_totp_secret",
        EditorPlaceholderTotpSecret => "editor.placeholder_totp_secret",
        EditorPlaceholderReplaceTotpSecret => "editor.placeholder_replace_totp_secret",
        EditorClearTotpSecretBanner => "editor.clear_totp_secret_banner",
        EditorTotpDigits => "editor.totp_digits",
        EditorTotpAlgorithm => "editor.totp_algorithm",
        EditorTotpPeriod => "editor.totp_period",
        EditorTotpPromptRegex => "editor.totp_prompt_regex",
        EditorPlaceholderTotpRegex => "editor.placeholder_totp_regex",
        EditorTotpLivePreview => "editor.totp_live_preview",
        EditorTotpKeychainNote => "editor.totp_keychain_note" (fn totp_keychain_note(vault)),
        EditorErrTotpSecretInvalid => "editor.err_totp_secret_invalid",
        EditorErrTotpPeriodRange => "editor.err_totp_period_range",
        EditorErrTotpRegexInvalid => "editor.err_totp_regex_invalid",
        TotpModalTitle => "totp.modal_title",
        TotpModalSubtitle => "totp.modal_subtitle" (fn totp_modal_subtitle(host)),
        TotpRemainingSecs => "totp.remaining_secs" (fn totp_remaining_secs(secs)),
        TotpCopyCode => "totp.copy_code",
        TotpCopied => "totp.copied",
        TotpLoading => "totp.loading",
        TotpMissingSecret => "totp.missing_secret",
        TotpVaultCanceled => "totp.vault_canceled",
        TooltipOpenTotp => "tooltip.open_totp",
        AuthTitleFido2Pin => "auth.title_fido2_pin",
        AuthSubtitleFido2Pin => "auth.subtitle_fido2_pin" (fn auth_subtitle_fido2_pin(target)),
        AuthPlaceholderFido2Pin => "auth.placeholder_fido2_pin",
        EditorFieldSetEnv => "editor.field_set_env",
        EditorPlaceholderSetEnv => "editor.placeholder_set_env",
        EditorFieldSendEnv => "editor.field_send_env",
        EditorPlaceholderSendEnv => "editor.placeholder_send_env",
        EditorOpensshActiveSummary => "editor.openssh_active_summary" (fn openssh_active_summary(summary)),
        EditorSectionRemoteShell => "editor.section_remote_shell",
        EditorRemoteShellOff => "editor.remote_shell.off",
        EditorRemoteShellInjectMemory => "editor.remote_shell.inject_memory",
        EditorRemoteShellInstallRemote => "editor.remote_shell.install_remote",
        EditorRemoteShellDescOff => "editor.remote_shell.desc_off",
        EditorRemoteShellDescInjectMemory => "editor.remote_shell.desc_inject_memory",
        EditorRemoteShellDescInstallRemote => "editor.remote_shell.desc_install_remote",
        EditorFieldStartupCmd => "editor.field_startup_cmd",
        EditorPlaceholderStartupCmd => "editor.placeholder_startup_cmd",
        EditorProxyNone => "editor.proxy_none",
        EditorProxyHttp => "editor.proxy_http",
        EditorProxySocks5 => "editor.proxy_socks5",
        EditorFieldProxyHost => "editor.field_proxy_host",
        EditorPlaceholderProxyHost => "editor.placeholder_proxy_host",
        EditorFieldProxyPort => "editor.field_proxy_port",
        EditorFieldProxyUser => "editor.field_proxy_user",
        EditorFieldProxyPassword => "editor.field_proxy_password",
        EditorPlaceholderReplaceProxyPw => "editor.placeholder_replace_proxy_pw",
        EditorPlaceholderProxyPw => "editor.placeholder_proxy_pw",
        EditorClearProxyPwBanner => "editor.clear_proxy_pw_banner",
        EditorSectionEnvironment => "editor.section_environment",
        EditorEnvNone => "editor.env_none",
        EditorEnvProd => "editor.env_prod",
        EditorEnvStaging => "editor.env_staging",
        EditorEnvDev => "editor.env_dev",
        EditorEnvTesting => "editor.env_testing",
        EditorEnvSandbox => "editor.env_sandbox",
        EditorEnvCustom => "editor.env_custom",
        EditorFieldEnvLabel => "editor.field_env_label",
        EditorPlaceholderEnvLabel => "editor.placeholder_env_label",
        EditorFieldEnvColor => "editor.field_env_color",
        EditorPlaceholderEnvColor => "editor.placeholder_env_color",
        EditorFieldEnvWatermark => "editor.field_env_watermark",
        EditorPlaceholderEnvWatermark => "editor.placeholder_env_watermark",
        EditorLabelTag => "editor.label_tag",
        EditorFavorite => "editor.favorite",
        EditorSyncSshConfigTitle => "editor.sync_ssh_config_title",
        EditorSyncSshConfigDesc => "editor.sync_ssh_config_desc" (fn sync_ssh_config_desc(alias, file)),
        EditorSavedInVault => "editor.saved_in_vault" (fn saved_in_vault(vault)),
        EditorClear => "editor.clear",
        EditorUndo => "editor.undo",
        EditorDelete => "editor.delete",
        EditorFooterHint => "editor.footer_hint",
        EditorCancel => "editor.cancel",
        EditorSaveHost => "editor.save_host",
        EditorSaveChanges => "editor.save_changes",
        EditorErrHostnameRequired => "editor.err_hostname_required",
        EditorErrHostnameWhitespace => "editor.err_hostname_whitespace",
        EditorErrUsernameRequired => "editor.err_username_required",
        EditorErrPortRange => "editor.err_port_range",
        EditorErrIdentityRequired => "editor.err_identity_required",
        EditorErrCustomAgentRequired => "editor.err_custom_agent_required",
        EditorErrProxyHostRequired => "editor.err_proxy_host_required",
        EditorErrProxyHostWhitespace => "editor.err_proxy_host_whitespace",
        EditorErrProxyPortRange => "editor.err_proxy_port_range",
        EditorErrEnvLabelRequired => "editor.err_env_label_required",
        EditorErrSetEnvInvalid => "editor.err_set_env_invalid",
        EditorErrProxyCommandInvalid => "editor.err_proxy_command_invalid",

        // SSH Key Manager modal
        KeymgrTitle => "keymgr.title",
        KeymgrTabKeys => "keymgr.tab_keys",
        KeymgrTabGenerate => "keymgr.tab_generate",
        KeymgrTabCopyId => "keymgr.tab_copy_id",
        KeymgrDirLabel => "keymgr.dir_label",
        KeymgrRefresh => "keymgr.refresh",
        KeymgrShowMd5 => "keymgr.show_md5",
        KeymgrScanning => "keymgr.scanning",
        KeymgrEmptyTitle => "keymgr.empty_title",
        KeymgrEmptyCta => "keymgr.empty_cta",
        KeymgrBadgeEncrypted => "keymgr.badge_encrypted",
        KeymgrBadgeCert => "keymgr.badge_cert",
        KeymgrBits => "keymgr.bits" (fn keymgr_bits(bits)),
        KeymgrFpSha256 => "keymgr.fp_sha256",
        KeymgrFpMd5 => "keymgr.fp_md5",
        KeymgrCopyPublicKey => "keymgr.copy_public_key",
        KeymgrDeployKey => "keymgr.deploy_key",
        KeymgrCopiedPublicKey => "keymgr.copied_public_key",
        KeymgrGenAlgorithm => "keymgr.gen_algorithm",
        KeymgrAlgEd25519 => "keymgr.alg_ed25519",
        KeymgrAlgEcdsaP256 => "keymgr.alg_ecdsa_p256",
        KeymgrAlgEcdsaP384 => "keymgr.alg_ecdsa_p384",
        KeymgrAlgRsa2048 => "keymgr.alg_rsa_2048",
        KeymgrAlgRsa4096 => "keymgr.alg_rsa_4096",
        KeymgrGenFilename => "keymgr.gen_filename",
        KeymgrGenFilenamePlaceholder => "keymgr.gen_filename_placeholder",
        KeymgrGenTargetPath => "keymgr.gen_target_path" (fn gen_target_path(path)),
        KeymgrGenComment => "keymgr.gen_comment",
        KeymgrGenCommentPlaceholder => "keymgr.gen_comment_placeholder",
        KeymgrGenPassphrase => "keymgr.gen_passphrase",
        KeymgrGenPassphrasePlaceholder => "keymgr.gen_passphrase_placeholder",
        KeymgrGenConfirmPassphrase => "keymgr.gen_confirm_passphrase",
        KeymgrGenConfirmPlaceholder => "keymgr.gen_confirm_placeholder",
        KeymgrGenSaveVault => "keymgr.gen_save_vault" (fn gen_save_vault(vault)),
        KeymgrGenOverwriteWarn => "keymgr.gen_overwrite_warn" (fn gen_overwrite_warn(path)),
        KeymgrGenOverwriteConfirm => "keymgr.gen_overwrite_confirm",
        KeymgrGenSubmit => "keymgr.gen_submit",
        KeymgrGenWorking => "keymgr.gen_working",
        KeymgrGenSuccess => "keymgr.gen_success" (fn gen_success(name, fp)),
        KeymgrGenSuccessSavedVault => "keymgr.gen_success_saved_vault" (fn gen_success_saved_vault(name, fp)),
        KeymgrErrFilenameRequired => "keymgr.err_filename_required",
        KeymgrErrFilenameInvalid => "keymgr.err_filename_invalid",
        KeymgrErrPassphraseMismatch => "keymgr.err_passphrase_mismatch",
        KeymgrErrOverwriteRequired => "keymgr.err_overwrite_required",
        KeymgrCopyidSelectKey => "keymgr.copyid_select_key",
        KeymgrCopyidSelectTarget => "keymgr.copyid_select_target",
        KeymgrCopyidLiveSessions => "keymgr.copyid_live_sessions",
        KeymgrCopyidSavedHosts => "keymgr.copyid_saved_hosts",
        KeymgrCopyidBadgeLive => "keymgr.copyid_badge_live",
        KeymgrCopyidBadgeSaved => "keymgr.copyid_badge_saved",
        KeymgrCopyidBadgeConfig => "keymgr.copyid_badge_config",
        KeymgrCopyidNoTargets => "keymgr.copyid_no_targets",
        KeymgrCopyidSubmit => "keymgr.copyid_submit",
        KeymgrCopyidWorking => "keymgr.copyid_working",
        KeymgrCopyidAdded => "keymgr.copyid_added" (fn copyid_added(target)),
        KeymgrCopyidAlreadyPresent => "keymgr.copyid_already_present" (fn copyid_already_present(target)),
        KeymgrCopyidErrNoKey => "keymgr.copyid_err_no_key",
        KeymgrCopyidErrNoTarget => "keymgr.copyid_err_no_target",
        KeymgrCopyidErrSessionGone => "keymgr.copyid_err_session_gone",
        KeymgrCopyidErrProfileGone => "keymgr.copyid_err_profile_gone",

        // Competitor Host Importer modal
        ImportTitle => "import.title",
        ImportSectionFormat => "import.section_format",
        ImportFmtAuto => "import.fmt_auto",
        ImportFmtTermiusJson => "import.fmt_termius_json",
        ImportFmtTermiusCsv => "import.fmt_termius_csv",
        ImportFmtTabby => "import.fmt_tabby",
        ImportFmtMobaXterm => "import.fmt_mobaxterm",
        ImportFmtXshell => "import.fmt_xshell",
        ImportFmtPuttyReg => "import.fmt_putty_reg",
        ImportFmtPuttyRegistry => "import.fmt_putty_registry",
        ImportFmtFinalShell => "import.fmt_finalshell",
        ImportModePath => "import.mode_path",
        ImportModePaste => "import.mode_paste",
        ImportFieldPath => "import.field_path",
        ImportPlaceholderPath => "import.placeholder_path",
        ImportFieldPaste => "import.field_paste",
        ImportPlaceholderPaste => "import.placeholder_paste",
        ImportPasteClipboard => "import.paste_clipboard",
        ImportReadWindowsRegistry => "import.read_windows_registry",
        ImportPreviewBtn => "import.preview_btn",
        ImportDetectedFormat => "import.detected_format" (fn detected_format(format)),
        ImportPasteStats => "import.paste_stats" (fn paste_stats(lines, chars)),
        ImportSectionPreview => "import.section_preview",
        ImportSummaryCounts => "import.summary_counts" (fn summary_counts(total, selected, duplicates, skipped)),
        ImportSelectAll => "import.select_all",
        ImportSelectNone => "import.select_none",
        ImportBadgeDuplicate => "import.badge_duplicate",
        ImportAuthAuto => "import.auth_auto",
        ImportAuthAgent => "import.auth_agent",
        ImportAuthPassword => "import.auth_password",
        ImportAuthPrivateKey => "import.auth_private_key",
        ImportAuthKbi => "import.auth_kbi",
        ImportWarningsHeading => "import.warnings_heading" (fn warnings_heading(count)),
        ImportSectionDuplicates => "import.section_duplicates",
        ImportDupSkip => "import.dup_skip",
        ImportDupOverwrite => "import.dup_overwrite",
        ImportDupKeepBoth => "import.dup_keep_both",
        ImportMergeBtn => "import.merge_btn" (fn merge_btn(count)),
        ImportMergeSummary => "import.merge_summary" (fn merge_summary(added, overwritten, skipped)),
        ImportEmptyPreview => "import.empty_preview",
        ImportErrPathRequired => "import.err_path_required",
        ImportErrPasteRequired => "import.err_paste_required",
        ImportErrNothingSelected => "import.err_nothing_selected",
        ImportErrRegistryWindowsOnly => "import.err_registry_windows_only",

        // Auth & Host Key & Hardware Key Touch modals
        HostkeyTitleMismatch => "hostkey.title_mismatch",
        HostkeyTitleUnknown => "hostkey.title_unknown",
        HostkeyDescMismatch => "hostkey.desc_mismatch" (fn hostkey_desc_mismatch(host)),
        HostkeyDescUnknown => "hostkey.desc_unknown" (fn hostkey_desc_unknown(host)),
        HostkeyMitmTitle => "hostkey.mitm_title",
        HostkeyMitmDesc => "hostkey.mitm_desc",
        HostkeyLabelHost => "hostkey.label_host",
        HostkeyExpectedFp => "hostkey.expected_fp",
        HostkeyReceivedFp => "hostkey.received_fp",
        HostkeyFp => "hostkey.fp",
        HostkeyCopy => "hostkey.copy",
        HostkeyRejectDisconnect => "hostkey.reject_disconnect",
        HostkeyReject => "hostkey.reject",
        HostkeyAcceptOnce => "hostkey.accept_once",
        HostkeyTrustSave => "hostkey.trust_save",
        AuthTitlePassword => "auth.title_password",
        AuthSubtitlePassword => "auth.subtitle_password" (fn auth_subtitle_password(target)),
        AuthPlaceholderPassword => "auth.placeholder_password",
        AuthTitlePassphrase => "auth.title_passphrase",
        AuthSubtitlePassphrase => "auth.subtitle_passphrase" (fn auth_subtitle_passphrase(path)),
        AuthPlaceholderPassphrase => "auth.placeholder_passphrase",
        AuthTitleKbi => "auth.title_kbi",
        AuthSubtitleKbi => "auth.subtitle_kbi" (fn auth_subtitle_kbi(target)),
        AuthPlaceholderKbi => "auth.placeholder_kbi",
        AuthSaveInVault => "auth.save_in_vault" (fn auth_save_in_vault(vault)),
        AuthAuthenticate => "auth.authenticate",
        Fido2Title => "fido2.title",
        Fido2Subtitle => "fido2.subtitle" (fn fido2_subtitle(host)),
        Fido2Waiting => "fido2.waiting",
        Fido2KeyType => "fido2.key_type",
        Fido2Application => "fido2.application",
        Fido2Fingerprint => "fido2.fingerprint",

        // Status bar & reconnect notices
        StatusReconnect => "status.reconnect",
        StatusReconnectNow => "status.reconnect_now",
        StatusCancel => "status.cancel",
        StatusReconnectingAttempt => "status.reconnecting_attempt" (fn status_reconnecting_attempt(attempt)),
        StatusReconnectingAttemptMax => "status.reconnecting_attempt_max" (fn status_reconnecting_attempt_max(attempt, max)),
        StatusReconnected => "status.reconnected",
        StatusReconnectCancelled => "status.reconnect_cancelled",
        StatusReconnectFailed => "status.reconnect_failed",
        WarningAgentForwardDenied => "warning.agent_forward_denied" (fn warning_agent_forward_denied(host)),
        WarningX11ForwardDenied => "warning.x11_forward_denied" (fn warning_x11_forward_denied(host)),
        WarningEnvRejected => "warning.env_rejected" (fn warning_env_rejected(host, vars)),
        WarningPtyDenied => "warning.pty_denied" (fn warning_pty_denied(host)),
        WarningCredSaveFailed => "warning.cred_save_failed" (fn warning_cred_save_failed(backend, detail)),
        WarningRemoteShellIntegFailed => "warning.remote_shell_integ_failed" (fn warning_remote_shell_integ_failed(host, detail)),
    }
}

define_catalog! {
    /// Typed command-palette translation keys owned by `"pawsh.ssh"` (`cmd.*`).
    pub catalog SshCmdKey (namespace = "cmd", catalog = "cmd") {
        CategorySsh => "category.ssh",
        ToggleSidebarTitle => "ssh.toggle_sidebar.title",
        ToggleSidebarDesc => "ssh.toggle_sidebar.desc",
        NewHostTitle => "ssh.new_host.title",
        NewHostDesc => "ssh.new_host.desc",
        ReconnectTitle => "ssh.reconnect.title",
        ReconnectDesc => "ssh.reconnect.desc",
        SyncConfigTitle => "ssh.sync_config.title",
        SyncConfigDesc => "ssh.sync_config.desc",
        KeyManagerTitle => "pawsh.ssh.key_manager.title",
        KeyManagerDesc => "pawsh.ssh.key_manager.desc",
        ImportHostsTitle => "pawsh.ssh.import_hosts.title",
        ImportHostsDesc => "pawsh.ssh.import_hosts.desc",
    }
}

/// Legacy alias for the English `ssh` translation bundle.
pub const BUNDLE_EN: TranslationBundle = SshKey::BUNDLE_EN;
/// Legacy alias for the Simplified Chinese `ssh` translation bundle.
pub const BUNDLE_ZH_CN: TranslationBundle = SshKey::BUNDLE_ZH_CN;
/// Legacy alias for the English `cmd` translation bundle.
pub const CMD_BUNDLE_EN: TranslationBundle = SshCmdKey::BUNDLE_EN;
/// Legacy alias for the Simplified Chinese `cmd` translation bundle.
pub const CMD_BUNDLE_ZH_CN: TranslationBundle = SshCmdKey::BUNDLE_ZH_CN;

/// All translation bundles contributed by `"pawsh.ssh"`.
pub const BUNDLES: &[TranslationBundle] =
    pawsh_core::concat_bundles!(SshKey::BUNDLES, SshCmdKey::BUNDLES);

/// Resolves a typed [`SshKey`] outside of a GPUI render pass (e.g. validation errors, background
/// banners) using the active global locale with compile-time static fallback.
#[inline]
pub fn localize(key: SshKey) -> String {
    pawsh_core::global_i18n().snapshot().msg(key).into_owned()
}

/// Formats a typed [`SshKey`] message outside of a GPUI render pass with locale-aware CLDR
/// pluralization and compile-time static fallback.
#[inline]
pub fn localize_fmt<const N: usize>(msg: FormattedMessage<'_, SshKey, N>) -> String {
    pawsh_core::global_i18n().snapshot().fmt(msg)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::{I18nRegistry, Locale, assert_catalog_valid};

    #[test]
    fn en_and_zh_cn_translation_bundles_have_exact_key_parity() {
        assert_catalog_valid!(SshKey);
        assert_catalog_valid!(SshCmdKey);

        let reg = I18nRegistry::new();
        reg.register_bundles(&pawsh_core::PluginId::from(crate::PLUGIN_ID), BUNDLES);
        let en = reg.snapshot();
        assert_eq!(
            en.msg(SshKey::SettingsLatencyTabTitle),
            "Show Latency in Tab Title"
        );
        assert!(!en.msg(SshKey::SettingsLatencyTabDesc).is_empty());

        reg.set_locale(Locale::ZhCn);
        let zh = reg.snapshot();
        assert_eq!(
            zh.msg(SshKey::SettingsLatencyTabTitle),
            "在标签页标题中显示延迟"
        );
        assert!(!zh.msg(SshKey::SettingsLatencyTabDesc).is_empty());
    }

    #[test]
    fn cldr_plurals_format_singular_and_plural_cleanly() {
        let reg = I18nRegistry::new();
        reg.register_bundles(&pawsh_core::PluginId::from(crate::PLUGIN_ID), BUNDLES);

        let snap_en = reg.snapshot();
        assert_eq!(
            snap_en.fmt(SshKey::sync_counts(1usize, 1usize, 2usize)),
            "1 file watched · 1 synced host · 2 imported"
        );
        assert_eq!(
            snap_en.fmt(SshKey::sync_counts(3usize, 0usize, 5usize)),
            "3 files watched · 0 synced hosts · 5 imported"
        );
        assert_eq!(
            snap_en.fmt(SshKey::paste_stats(1usize, 1usize)),
            "1 line · 1 char"
        );
        assert_eq!(
            snap_en.fmt(SshKey::paste_stats(12usize, 340usize)),
            "12 lines · 340 chars"
        );
        assert_eq!(
            snap_en.fmt(SshKey::summary_counts(1usize, 1usize, 1usize, 0usize)),
            "1 host · 1 selected · 1 duplicate · 0 skipped"
        );
        assert_eq!(
            snap_en.fmt(SshKey::summary_counts(4usize, 3usize, 2usize, 1usize)),
            "4 hosts · 3 selected · 2 duplicates · 1 skipped"
        );
        assert_eq!(snap_en.fmt(SshKey::merge_btn(1usize)), "Import 1 Host");
        assert_eq!(snap_en.fmt(SshKey::merge_btn(5usize)), "Import 5 Hosts");

        reg.set_locale(Locale::ZhCn);
        let snap_zh = reg.snapshot();
        assert_eq!(
            snap_zh.fmt(SshKey::sync_counts(2usize, 3usize, 1usize)),
            "已监控 2 个文件 · 3 个已同步主机 · 1 个仅导入"
        );
        assert_eq!(snap_zh.fmt(SshKey::merge_btn(3usize)), "导入 3 台主机");
    }
}
