//! Compile-time checked bilingual (`en` + `zh-CN`) translation catalogs for
//! `pawsh.ssh_tunnels`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    /// Typed UI & message translation keys (`ssh_tunnels.*` namespace).
    pub catalog SshTunnelsKey (namespace = "ssh_tunnels", catalog = "ssh_tunnels") {
        // Titles & settings tab
        Title => "title",
        SettingsTab => "settings_tab",

        // KPIs
        KpiActive => "kpi.active",
        KpiTotal => "kpi.total",
        KpiUpload => "kpi.upload",
        KpiDownload => "kpi.download",
        KpiConnections => "kpi.connections",
        KpiConflicts => "kpi.conflicts" (fn kpi_conflicts(count)),

        // Filters
        FilterAll => "filter.all",
        FilterLocal => "filter.local",
        FilterRemote => "filter.remote",
        FilterDynamic => "filter.dynamic",
        FilterActive => "filter.active",

        // Toolbar & card actions
        ActionNew => "action.new",
        ActionImport => "action.import",
        ActionStopAll => "action.stop_all",
        ActionReprobe => "action.reprobe",
        ActionEnable => "action.enable",
        ActionDisable => "action.disable",
        ActionEdit => "action.edit",
        ActionDelete => "action.delete",
        ActionSave => "action.save",
        ActionCancel => "action.cancel",
        ActionSwitchPort => "action.switch_port" (fn action_switch_port(port)),
        ActionOpenPage => "action.open_page",

        // Statuses
        StatusStopped => "status.stopped",
        StatusStarting => "status.starting",
        StatusActive => "status.active",
        StatusActivePort => "status.active_port" (fn status_active_port(port)),
        StatusReconnecting => "status.reconnecting",
        StatusError => "status.error",

        // Badges & metadata
        BadgeLiveSession => "badge.live_session",
        BadgeStandalone => "badge.standalone",
        BadgeAutoStart => "badge.auto_start",
        BadgeUnassignedHost => "badge.unassigned_host",
        StatsTx => "stats.tx",
        StatsRx => "stats.rx",
        StatsConns => "stats.conns",
        StatsFailed => "stats.failed",
        ConflictTitle => "conflict.title",

        // Form fields
        FormTitleNew => "form.title_new",
        FormTitleEdit => "form.title_edit",
        FormMode => "form.mode",
        FormName => "form.name",
        FormNamePlaceholder => "form.name_placeholder",
        FormHostProfile => "form.host_profile",
        FormNoHosts => "form.no_hosts",
        FormBindHost => "form.bind_host",
        FormLocalPort => "form.local_port",
        FormRemoteBindHost => "form.remote_bind_host",
        FormRemotePort => "form.remote_port",
        FormTargetHost => "form.target_host",
        FormTargetPort => "form.target_port",
        FormLocalTargetHost => "form.local_target_host",
        FormLocalTargetPort => "form.local_target_port",
        FormNotes => "form.notes",
        FormAutoStart => "form.auto_start",

        // Validation & notices
        ErrNameRequired => "err.name_required",
        ErrHostRequired => "err.host_required",
        ErrInvalidLocalPort => "err.invalid_local_port",
        ErrInvalidTargetHost => "err.invalid_target_host",
        ErrInvalidTargetPort => "err.invalid_target_port",
        ErrProfileMissing => "err.profile_missing",
        NoticeImported => "notice.imported" (fn notice_imported(count)),
        NoticeImportNone => "notice.import_none",
        NoticePortSwitched => "notice.port_switched" (fn notice_port_switched(port)),
        NoticeStoppedAll => "notice.stopped_all",

        // Empty states
        EmptyTitle => "empty.title",
        EmptyFiltered => "empty.filtered",

        // Status bar & settings
        StatusBarActive => "status_bar.active" (fn status_bar_active(count)),
        StatusBarIdle => "status_bar.idle",
        SettingsSectionBehavior => "settings.section_behavior",
        SettingsAutoStartTitle => "settings.auto_start_title",
        SettingsConflictTitle => "settings.conflict_title",
        SettingsConflictDesc => "settings.conflict_desc",
        SettingsStatusBarTitle => "settings.status_bar_title",
        SettingsRefreshTitle => "settings.refresh_title",
        TooltipClose => "tooltip.close",

        // Quick DB / Generic Port Forward Templates via SSH Host
        QuickSectionTitle => "quick.section_title",
        QuickSectionSubtitle => "quick.section_subtitle",
        QuickViaSshHost => "quick.via_ssh_host",
        QuickViaHost => "quick.via_host" (fn quick_via_host(host)),
        QuickSshDisabled => "quick.ssh_disabled",
        QuickNoHosts => "quick.no_hosts",
        QuickTemplatePostgres => "quick.template.postgres",
        QuickTemplateMysql => "quick.template.mysql",
        QuickTemplateRedis => "quick.template.redis",
        QuickTemplateMongodb => "quick.template.mongodb",
        QuickTemplateCustom => "quick.template.custom",
        QuickCustomizeTarget => "quick.customize_target",
        QuickRemoteHost => "quick.remote_host",
        QuickRemotePort => "quick.remote_port",
        QuickLaunchCustom => "quick.launch_custom",
        QuickCopyEndpoint => "quick.copy_endpoint",
        QuickStop => "quick.stop",
        QuickActiveHeading => "quick.active_heading",
        QuickToastReadyTitle => "quick.toast.ready_title" (fn quick_toast_ready_title(template)),
        QuickToastReadyBody => "quick.toast.ready_body" (fn quick_toast_ready_body(endpoint, host)),
        QuickToastCopiedTitle => "quick.toast.copied_title",
        QuickToastCopiedBody => "quick.toast.copied_body" (fn quick_toast_copied_body(endpoint)),
        QuickToastErrorTitle => "quick.toast.error_title",
        QuickErrSshDisabled => "quick.err.ssh_disabled",
        QuickErrNoHost => "quick.err.no_host",
        QuickErrInvalidTarget => "quick.err.invalid_target",
        QuickErrHostNotFound => "quick.err.host_not_found" (fn quick_err_host_not_found(host)),
        QuickErrInvalidTargetDetail => "quick.err.invalid_target_detail" (fn quick_err_invalid_target_detail(detail)),
        QuickErrTimedOut => "quick.err.timed_out" (fn quick_err_timed_out(secs)),
        QuickErrCancelled => "quick.err.cancelled",
        QuickErrConnectionFailed => "quick.err.connection_failed" (fn quick_err_connection_failed(detail)),
    }
}

pawsh_core::define_catalog! {
    /// Typed command palette & category translation keys (`cmd.*` namespace).
    pub catalog SshTunnelsCmdKey (namespace = "cmd", catalog = "cmd") {
        OpenTitle => "pawsh.ssh_tunnels.open.title",
        OpenDesc => "pawsh.ssh_tunnels.open.desc",
        StopAllTitle => "pawsh.ssh_tunnels.stop_all.title",
        StopAllDesc => "pawsh.ssh_tunnels.stop_all.desc",
        ImportConfigTitle => "pawsh.ssh_tunnels.import_config.title",
        ImportConfigDesc => "pawsh.ssh_tunnels.import_config.desc",
        QuickPostgresTitle => "pawsh.ssh_tunnels.quick_postgres.title",
        QuickPostgresDesc => "pawsh.ssh_tunnels.quick_postgres.desc",
        QuickMysqlTitle => "pawsh.ssh_tunnels.quick_mysql.title",
        QuickMysqlDesc => "pawsh.ssh_tunnels.quick_mysql.desc",
        QuickRedisTitle => "pawsh.ssh_tunnels.quick_redis.title",
        QuickRedisDesc => "pawsh.ssh_tunnels.quick_redis.desc",
        QuickMongodbTitle => "pawsh.ssh_tunnels.quick_mongodb.title",
        QuickMongodbDesc => "pawsh.ssh_tunnels.quick_mongodb.desc",
        QuickCustomTitle => "pawsh.ssh_tunnels.quick_custom.title",
        QuickCustomDesc => "pawsh.ssh_tunnels.quick_custom.desc",
        CategoryNetwork => "category.network",
    }
}

pub const SSH_TUNNELS_BUNDLE_EN: TranslationBundle = SshTunnelsKey::BUNDLE_EN;
pub const SSH_TUNNELS_BUNDLE_ZH_CN: TranslationBundle = SshTunnelsKey::BUNDLE_ZH_CN;

pub const SSH_TUNNELS_BUNDLES: &[TranslationBundle] =
    pawsh_core::concat_bundles!(SshTunnelsKey::BUNDLES, SshTunnelsCmdKey::BUNDLES);

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::Locale;

    #[test]
    fn catalogs_are_valid_and_pluralize_cleanly() {
        pawsh_core::assert_catalog_valid!(SshTunnelsKey);
        pawsh_core::assert_catalog_valid!(SshTunnelsCmdKey);

        assert_eq!(
            SshTunnelsKey::kpi_conflicts(1usize).format_static(Locale::En),
            "1 port conflict"
        );
        assert_eq!(
            SshTunnelsKey::kpi_conflicts(3usize).format_static(Locale::En),
            "3 port conflicts"
        );
        assert_eq!(
            SshTunnelsKey::notice_imported(1usize).format_static(Locale::En),
            "Imported 1 tunnel."
        );
        assert_eq!(
            SshTunnelsKey::notice_imported(2usize).format_static(Locale::En),
            "Imported 2 tunnels."
        );
    }
}
