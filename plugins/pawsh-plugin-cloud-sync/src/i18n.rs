//! Bilingual `en` + `zh-CN` translation bundles for `pawsh.cloud_sync`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    pub catalog CloudSyncKey (namespace = "cloud_sync", catalog = "cloud_sync") {
        TabLabel => "tab.label",
        TabDescription => "tab.description",
        SettingsTitle => "settings.title",
        SubEncryptionTitle => "submenu.encryption.title",
        SubEncryptionDesc => "submenu.encryption.desc",
        SubProviderTitle => "submenu.provider.title",
        SubProviderDesc => "submenu.provider.desc",
        SubScopesTitle => "submenu.scopes.title",
        SubScopesDesc => "submenu.scopes.desc",
        SubHistoryTeamsTitle => "submenu.history_teams.title",
        SubHistoryTeamsDesc => "submenu.history_teams.desc",
        OverviewScopesBadge => "overview.scopes_badge" (fn overview_scopes_badge(enabled, total)),
        OverviewTeamsBadge => "overview.teams_badge" (fn overview_teams_badge(count)),
        OverviewHistoryTeamsBadge => "overview.history_teams_badge" (fn overview_history_teams_badge(snapshots, teams)),
        StatusLocked => "status.locked",
        StatusReady => "status.ready",
        StatusTesting => "status.testing",
        StatusPushing => "status.pushing",
        StatusPulling => "status.pulling",
        StatusUnlocking => "status.unlocking",
        StatusLocking => "status.locking",
        StatusMerging => "status.merging",
        StatusRollingBack => "status.rolling_back",
        StatusTeamSyncing => "status.team_syncing",
        StatusSynced => "status.synced",
        StatusConflict => "status.conflict",
        StatusError => "status.error",
        ActionTest => "action.test",
        ActionPush => "action.push",
        ActionPull => "action.pull",
        ActionUnlock => "action.unlock",
        ActionLock => "action.lock",
        ActionSaveCreds => "action.save_creds",
        ActionPullRemote => "action.pull_remote",
        ActionForcePush => "action.force_push",
        ActionDismiss => "action.dismiss",
        ActionResolveConflicts => "action.resolve_conflicts",
        ActionOpenHistory => "action.open_history",
        ActionCreateCheckpoint => "action.create_checkpoint",
        ActionClose => "action.close",
        ActionCancel => "action.cancel",
        ActionSave => "action.save",
        SectionEncryption => "section.encryption",
        FieldPassphrase => "field.passphrase",
        PlaceholderPassphrase => "placeholder.passphrase",
        FieldCipher => "field.cipher",
        CipherAes256Gcm => "cipher.aes256gcm",
        CipherChaCha20 => "cipher.chacha20",
        FieldKdfProfile => "field.kdf_profile",
        KdfInteractive => "kdf.interactive",
        KdfSensitive => "kdf.sensitive",
        TooltipShowSecret => "tooltip.show_secret",
        TooltipHideSecret => "tooltip.hide_secret",
        HintVaultPresent => "hint.vault_present",
        HintSessionVaultSealed => "hint.session_vault_sealed",
        VaultUnlockedSummaryDisk => "vault.unlocked_summary_disk",
        VaultUnlockedSummaryPendingSave => "vault.unlocked_summary_pending_save",
        VaultUnlockedSummarySession => "vault.unlocked_summary_session",
        VaultUnlockedSummaryEmpty => "vault.unlocked_summary_empty",
        ToggleRememberCreds => "toggle.remember_creds",
        ToggleRememberCredsDesc => "toggle.remember_creds_desc",
        SecretBadgeSaved => "secret.badge.saved",
        SecretBadgeReady => "secret.badge.ready",
        SecretBadgeSession => "secret.badge.session",
        SecretBadgeLockedSaved => "secret.badge.locked_saved",
        SecretBadgeRequired => "secret.badge.required",
        PlaceholderSecretLockedSaved => "placeholder.secret_locked_saved",
        PlaceholderWebDavPassword => "placeholder.webdav_password",
        PlaceholderWebDavToken => "placeholder.webdav_token",
        PlaceholderS3SecretKey => "placeholder.s3_secret_key",
        NoticeUnlockedInMemory => "notice.unlocked_in_memory",
        NoticeUnlockedRestoredDisk => "notice.unlocked_restored_disk",
        NoticeUnlockedRestoredSession => "notice.unlocked_restored_session",
        NoticeCredsSaved => "notice.creds_saved",
        NoticeCredsMemoryOnly => "notice.creds_memory_only",
        NoticeNoRemoteVault => "notice.no_remote_vault",
        NoticePushed => "notice.pushed" (fn notice_pushed(rev)),
        NoticePulled => "notice.pulled" (fn notice_pulled(device, rev)),
        NoticeConflictMerged => "notice.conflict_merged",
        NoticeCheckpointSaved => "notice.checkpoint_saved",
        NoticeRolledBack => "notice.rolled_back" (fn notice_rolled_back(rev)),
        ErrWeakPassphrase => "err.weak_passphrase",
        ErrWrongPassphrase => "err.wrong_passphrase",
        ErrUnlockRequiredForSync => "err.unlock_required_for_sync",
        ErrUnlockRequiredForTest => "err.unlock_required_for_test",
        ErrUnlockRequiredForSave => "err.unlock_required_for_save",
        ErrUnlockRequiredForAction => "err.unlock_required_for_action",
        ErrMissingS3Credentials => "err.missing_s3_credentials",
        ErrMissingS3AccessKey => "err.missing_s3_access_key",
        ErrMissingS3SecretKey => "err.missing_s3_secret_key",
        ErrMissingGithubPat => "err.missing_github_pat",
        ErrMissingEndpointUrl => "err.missing_endpoint_url",
        ErrInvalidS3Bucket => "err.invalid_s3_bucket",
        ErrMissingFolderPath => "err.missing_folder_path",
        ErrHttpsRequired => "err.https_required",
        SectionProvider => "section.provider",
        ProviderGithubGist => "provider.github_gist",
        ProviderWebDav => "provider.webdav",
        ProviderS3 => "provider.s3",
        ProviderFolder => "provider.folder",
        FieldGithubPat => "field.github_pat",
        PlaceholderGithubPat => "placeholder.github_pat",
        FieldGistId => "field.gist_id",
        PlaceholderGistId => "placeholder.gist_id",
        FieldGistFilename => "field.gist_filename",
        FieldWebDavUrl => "field.webdav_url",
        PlaceholderWebDavUrl => "placeholder.webdav_url",
        FieldWebDavPath => "field.webdav_path",
        FieldWebDavAuth => "field.webdav_auth",
        AuthBasic => "auth.basic",
        AuthBearer => "auth.bearer",
        FieldWebDavUsername => "field.webdav_username",
        FieldWebDavPassword => "field.webdav_password",
        FieldWebDavToken => "field.webdav_token",
        ToggleAllowHttp => "toggle.allow_http",
        FieldS3Endpoint => "field.s3_endpoint",
        PlaceholderS3Endpoint => "placeholder.s3_endpoint",
        FieldS3Region => "field.s3_region",
        FieldS3Bucket => "field.s3_bucket",
        FieldS3ObjectKey => "field.s3_object_key",
        FieldS3AccessKey => "field.s3_access_key",
        FieldS3SecretKey => "field.s3_secret_key",
        ToggleS3PathStyle => "toggle.s3_path_style",
        ToggleS3PathStyleDesc => "toggle.s3_path_style_desc",
        FieldFolderPath => "field.folder_path",
        PlaceholderFolderPath => "placeholder.folder_path",
        FieldFolderFilename => "field.folder_filename",
        SectionScopes => "section.scopes",
        ScopeCore => "scope.core",
        ScopeCoreDesc => "scope.core_desc",
        ScopeAppearance => "scope.appearance",
        ScopeAppearanceDesc => "scope.appearance_desc",
        ScopePlugins => "scope.plugins",
        ScopePluginsDesc => "scope.plugins_desc",
        ScopeHosts => "scope.hosts",
        ScopeHostsDesc => "scope.hosts_desc",
        ScopeKeybindings => "scope.keybindings",
        ScopeKeybindingsDesc => "scope.keybindings_desc",
        ScopeLaunchConfigs => "scope.launch_configs",
        ScopeLaunchConfigsDesc => "scope.launch_configs_desc",
        ScopeRunbooks => "scope.runbooks",
        ScopeRunbooksDesc => "scope.runbooks_desc",
        ScopeHistory => "scope.history",
        ScopeHistoryDesc => "scope.history_desc",
        ScopeStatusSynced => "scope.status.synced" (fn scope_status_synced(count)),
        ScopeStatusSkipped => "scope.status.skipped",
        ScopeStatusError => "scope.status.error",
        ScopeShortHosts => "scope.short.hosts",
        ScopeShortKeybindings => "scope.short.keybindings",
        ScopeShortLaunchConfigs => "scope.short.launch_configs",
        ScopeShortRunbooks => "scope.short.runbooks",
        ScopeShortHistory => "scope.short.history",
        SectionVault => "section.vault",
        ScopeEncryptedVault => "scope.encrypted_vault",
        ScopeVaultSshCreds => "scope.vault_ssh_creds",
        ScopeVaultSshKeys => "scope.vault_ssh_keys",
        ScopeVaultPluginScopes => "scope.vault_plugin_scopes",
        VaultContributorsActive => "vault.contributors_active" (fn vault_contributors_active(count)),
        VaultContributorsNone => "vault.contributors_none",
        ToggleAutoSync => "toggle.auto_sync",
        ToggleAutoSyncDesc => "toggle.auto_sync_desc",
        FieldAutoSyncInterval => "field.auto_sync_interval",
        AutoSyncIntervalSecs => "auto_sync.interval_secs" (fn auto_sync_interval_secs(secs)),
        AutoSyncIntervalMins => "auto_sync.interval_mins" (fn auto_sync_interval_mins(mins)),
        ConflictBanner => "conflict.banner" (fn conflict_banner(device, rev, time)),
        ConflictModalTitle => "conflict.modal.title",
        ConflictModalSubtitle => "conflict.modal.subtitle" (fn conflict_modal_subtitle(vault, rev, device, time, count, auto)),
        ConflictAcceptAllLocal => "conflict.accept_all_local",
        ConflictAcceptAllRemote => "conflict.accept_all_remote",
        ConflictApplyMerged => "conflict.apply_merged",
        ConflictUseLocal => "conflict.use_local",
        ConflictUseRemote => "conflict.use_remote",
        ConflictLocalCol => "conflict.local_col",
        ConflictRemoteCol => "conflict.remote_col",
        ConflictSecretBadge => "conflict.secret_badge",
        ConflictReveal => "conflict.reveal",
        ConflictHide => "conflict.hide",
        ConflictFilterAll => "conflict.filter_all" (fn conflict_filter_all(count)),
        ConflictCatSettings => "conflict.cat.settings",
        ConflictCatSshHost => "conflict.cat.ssh_host",
        ConflictCatSshTunnel => "conflict.cat.ssh_tunnel",
        ConflictCatCredential => "conflict.cat.credential",
        ConflictCatSshKey => "conflict.cat.ssh_key",
        ConflictCatSnippet => "conflict.cat.snippet",
        ConflictCatTrigger => "conflict.cat.trigger",
        ConflictCatTheme => "conflict.cat.theme",
        ConflictCatPluginScope => "conflict.cat.plugin_scope",
        ConflictEmpty => "conflict.empty",
        ConflictSummaryFooter => "conflict.summary_footer" (fn conflict_summary_footer(local, remote)),
        SectionHistory => "section.history",
        HistorySummary => "history.summary" (fn history_summary(count, max)),
        HistoryModalTitle => "history.modal.title",
        HistoryModalSubtitle => "history.modal.subtitle" (fn history_modal_subtitle(vault, count)),
        HistoryEmpty => "history.empty",
        HistoryInspect => "history.inspect",
        HistoryRollback => "history.rollback",
        HistoryConfirmRollback => "history.confirm_rollback",
        HistoryRollbackWarning => "history.rollback_warning" (fn history_rollback_warning(rev, time)),
        HistoryInspectedTitle => "history.inspected_title",
        HistoryInspectedCreds => "history.inspected_creds" (fn history_inspected_creds(items)),
        HistoryInspectedScopes => "history.inspected_scopes" (fn history_inspected_scopes(items)),
        HistoryItemCounts => "history.item_counts" (fn history_item_counts(sections, hosts, tunnels, creds, keys, scopes)),
        HistoryHashLabel => "history.hash_label" (fn history_hash_label(hash)),
        HistoryReasonPrePush => "history.reason.pre_push",
        HistoryReasonPostPush => "history.reason.post_push",
        HistoryReasonPrePull => "history.reason.pre_pull",
        HistoryReasonPostPull => "history.reason.post_pull",
        HistoryReasonPreMerge => "history.reason.pre_merge",
        HistoryReasonPreRollback => "history.reason.pre_rollback",
        HistoryReasonManual => "history.reason.manual",
        SectionTeamVaults => "section.team_vaults",
        TeamAdd => "team.add",
        TeamEmpty => "team.empty",
        TeamRoleReadOnly => "team.role.read_only",
        TeamRoleReadWrite => "team.role.read_write",
        TeamSwitchToRw => "team.switch_to_rw",
        TeamSwitchToRo => "team.switch_to_ro",
        TeamUnlocked => "team.unlocked",
        TeamLocked => "team.locked",
        TeamUnlock => "team.unlock",
        TeamLock => "team.lock",
        TeamPull => "team.pull",
        TeamPush => "team.push",
        TeamHistory => "team.history",
        TeamConfigure => "team.configure",
        TeamRemove => "team.remove",
        TeamReadonlyPushBlocked => "team.readonly_push_blocked",
        TeamReadonlyItemsBadge => "team.readonly_items_badge" (fn team_readonly_items_badge(count)),
        TeamSyncedItemsBadge => "team.synced_items_badge" (fn team_synced_items_badge(count)),
        TeamCatHosts => "team.cat.hosts",
        TeamCatEnvTags => "team.cat.env_tags",
        TeamCatTunnels => "team.cat.tunnels",
        TeamCatSnippets => "team.cat.snippets",
        TeamCatCredentials => "team.cat.credentials",
        TeamEditorTitleNew => "team.editor.title_new",
        TeamEditorTitleEdit => "team.editor.title_edit",
        TeamFieldName => "team.field.name",
        TeamPlaceholderName => "team.placeholder.name",
        TeamFieldVaultId => "team.field.vault_id",
        TeamPlaceholderVaultId => "team.placeholder.vault_id",
        TeamFieldPassphrase => "team.field.passphrase",
        TeamPlaceholderPassphrase => "team.placeholder.passphrase",
        TeamFieldRole => "team.field.role",
        TeamFieldCategories => "team.field.categories",
        TeamFieldFolderOverride => "team.field.folder_override",
        TeamPlaceholderFolderOverride => "team.placeholder.folder_override",
        TeamFieldGistOverride => "team.field.gist_override",
        TeamPlaceholderGistOverride => "team.placeholder.gist_override",
        TeamUnlockPlaceholder => "team.unlock_placeholder",
        TeamRoleOwner => "team.role.owner",
        TeamRoleAdmin => "team.role.admin",
        TeamRoleEditor => "team.role.editor",
        TeamRoleViewer => "team.role.viewer",
        TeamSignedBadge => "team.signed_badge",
        TeamEncRotationBadge => "team.enc_rotation_badge",
        TeamSecurityAuditBtn => "team.security_audit_btn",
        TeamSecurityTitle => "team.security.title",
        TeamSecuritySubtitle => "team.security.subtitle" (fn team_security_subtitle(name, epoch)),
        TeamRotationWarningBanner => "team.security.rotation_warning",
        TeamRotationAckBtn => "team.security.rotation_ack",
        TeamSigningSection => "team.security.signing_section",
        TeamSigningKeyActive => "team.security.key_active" (fn team_signing_key_active(key_id)),
        TeamSigningKeyMissing => "team.security.key_missing",
        TeamSigningKeyInitBtn => "team.security.key_init",
        TeamSigningKeyRotateBtn => "team.security.key_rotate",
        TeamSigningKeyRotateRevokeBtn => "team.security.key_rotate_revoke",
        TeamMembersSection => "team.security.members_section",
        TeamRevokedKeysSection => "team.security.revoked_section",
        TeamRevokeKeyBtn => "team.security.revoke_key",
        TeamAuditSection => "team.security.audit_section",
        TeamAuditChainVerified => "team.security.audit_verified" (fn team_audit_chain_verified(count)),
        TeamAuditChainTampered => "team.security.audit_tampered" (fn team_audit_chain_tampered(count)),
        TeamAuditSearchPlaceholder => "team.security.audit_search_placeholder",
        TeamAuditFilterAll => "team.security.audit_filter_all",
        TeamAuditFilterPush => "team.security.audit_filter_push",
        TeamAuditFilterManifest => "team.security.audit_filter_manifest",
        TeamAuditFilterKeys => "team.security.audit_filter_keys",
        TeamAuditFilterRejected => "team.security.audit_filter_rejected",
        TeamAuditBadgeVerified => "team.security.badge_verified",
        TeamAuditBadgeHistorical => "team.security.badge_historical",
        TeamAuditBadgeUnsigned => "team.security.badge_unsigned",
        TeamAuditBadgeTampered => "team.security.badge_tampered",
        TeamAuditEmpty => "team.security.audit_empty",
        TeamAuditActionPush => "team.security.action.push",
        TeamAuditActionManifest => "team.security.action.manifest",
        TeamAuditActionMemberAdded => "team.security.action.member_added",
        TeamAuditActionRoleChanged => "team.security.action.role_changed",
        TeamAuditActionKeyRotated => "team.security.action.key_rotated",
        TeamAuditActionKeyRevoked => "team.security.action.key_revoked",
        TeamAuditActionRejected => "team.security.action.rejected",
        TeamRevokeReasonUi => "team.security.revoke_reason.ui",
        TeamRevokeReasonSelfRotation => "team.security.revoke_reason.self_rotation",
        TeamRevokeReasonAdmin => "team.security.revoke_reason.admin",
        TeamViewerSwitchBlocked => "team.security.viewer_switch_blocked",
        MetaLastSync => "meta.last_sync" (fn meta_last_sync(time, rev)),
        MetaNeverSynced => "meta.never_synced",
    }
}

pawsh_core::define_catalog! {
    pub catalog CloudSyncCmdKey (namespace = "cmd", catalog = "cmd") {
        PushTitle => "cloud_sync.push.title",
        PushDesc => "cloud_sync.push.desc",
        PullTitle => "cloud_sync.pull.title",
        PullDesc => "cloud_sync.pull.desc",
        OpenSettingsTitle => "cloud_sync.open_settings.title",
        OpenSettingsDesc => "cloud_sync.open_settings.desc",
        OpenHistoryTitle => "cloud_sync.open_history.title",
        OpenHistoryDesc => "cloud_sync.open_history.desc",
        OpenConflictDiffTitle => "cloud_sync.open_conflict_diff.title",
        OpenConflictDiffDesc => "cloud_sync.open_conflict_diff.desc",
    }
}

pub const BUNDLES: &[TranslationBundle] =
    pawsh_core::concat_bundles!(CloudSyncKey::BUNDLES, CloudSyncCmdKey::BUNDLES);

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::Locale;

    #[test]
    fn cloud_sync_catalogs_are_valid_and_plurals_format() {
        pawsh_core::assert_catalog_valid!(CloudSyncKey);
        pawsh_core::assert_catalog_valid!(CloudSyncCmdKey);

        let reg = pawsh_core::I18nRegistry::new();
        reg.register_bundles(&pawsh_core::PluginId::new("pawsh.cloud_sync"), BUNDLES);
        let en_snap = reg.snapshot();
        assert_eq!(en_snap.t("cloud_sync.tab.label"), "Cloud Sync");
        assert_eq!(
            en_snap.t("cloud_sync.conflict.modal.title"),
            "Resolve Sync Conflicts"
        );
        assert_eq!(en_snap.t("cloud_sync.team.role.read_only"), "Read-Only");
        assert_eq!(
            en_snap.t("cmd.cloud_sync.push.title"),
            "Cloud Sync: Push Settings Now"
        );
        assert_eq!(
            en_snap.t("cmd.cloud_sync.open_history.title"),
            "Cloud Sync: Revision History & Rollback"
        );
        assert_eq!(
            en_snap.fmt(CloudSyncKey::history_summary(1usize, 32usize)),
            "1 snapshot stored (max 32)."
        );
        assert_eq!(
            en_snap.fmt(CloudSyncKey::history_summary(3usize, 32usize)),
            "3 snapshots stored (max 32)."
        );
        assert_eq!(
            en_snap.fmt(CloudSyncKey::team_readonly_items_badge(1usize)),
            "1 Read-Only Team Item"
        );
        assert_eq!(
            en_snap.fmt(CloudSyncKey::team_readonly_items_badge(4usize)),
            "4 Read-Only Team Items"
        );

        reg.set_locale(Locale::ZhCn);
        let zh_snap = reg.snapshot();
        assert_eq!(zh_snap.t("cloud_sync.tab.label"), "云端同步");
        assert_eq!(zh_snap.t("cloud_sync.conflict.modal.title"), "解决同步冲突");
        assert_eq!(zh_snap.t("cloud_sync.team.role.read_only"), "只读");
        assert_eq!(
            zh_snap.t("cmd.cloud_sync.push.title"),
            "云端同步：立即推送配置"
        );
        assert_eq!(
            zh_snap.t("cmd.cloud_sync.open_history.title"),
            "云端同步：历史快照与回滚"
        );
        assert_eq!(
            zh_snap.fmt(CloudSyncKey::history_summary(1usize, 32usize)),
            "本地保留 1 个快照（上限 32 个）。"
        );
        assert_eq!(
            en_snap.t("cloud_sync.err.unlock_required_for_sync"),
            "Vault is locked. Enter your sync passphrase and click Unlock Vault before syncing."
        );
        assert_eq!(
            zh_snap.t("cloud_sync.err.unlock_required_for_sync"),
            "保险库已锁定，请先输入同步口令并点击“解锁保险库”后再执行同步。"
        );
        assert_eq!(
            en_snap.t("cloud_sync.secret.badge.locked_saved"),
            "Saved · Locked"
        );
        assert_eq!(
            zh_snap.t("cloud_sync.secret.badge.locked_saved"),
            "已保存 · 已锁定"
        );
        assert_eq!(
            en_snap.fmt(CloudSyncKey::notice_pushed(5usize)),
            "Pushed encrypted vault (rev 5)."
        );
        assert_eq!(
            zh_snap.fmt(CloudSyncKey::notice_pushed(5usize)),
            "已加密推送至云端（版本 5）。"
        );
    }
}
