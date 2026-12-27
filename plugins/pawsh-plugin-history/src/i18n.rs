//! Compile-time checked bilingual (`en` + `zh-CN`) catalog for `pawsh.history`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    /// Typed UI translation keys under namespace `"history_panel"`.
    pub catalog HistoryPanelKey (namespace = "history_panel", catalog = "history_panel") {
        PanelTitle => "panel.title",
        TooltipTogglePanel => "tooltip.toggle_panel",
        TooltipMoveLeft => "tooltip.move_left",
        TooltipMoveRight => "tooltip.move_right",
        TooltipFetchRemote => "tooltip.fetch_remote",
        TooltipFetchingRemote => "tooltip.fetching_remote",
        TooltipClose => "tooltip.close",
        SearchPlaceholder => "search.placeholder",
        ClearSearch => "search.clear",
        ScopeAll => "scope.all",
        ScopeLocal => "scope.local",
        ScopeRemote => "scope.remote",
        ScopeThisHost => "scope.this_host",
        ScopeThisCwd => "scope.this_cwd",
        ScopeFailed => "scope.failed",
        DateAll => "date.all",
        DateToday => "date.today",
        Date7d => "date.7d",
        Date30d => "date.30d",
        SessionLocalBadge => "session.local_badge",
        SessionRemoteBadge => "session.remote_badge",
        SessionNoActive => "session.none",
        ActionInsert => "action.insert",
        ActionRun => "action.run",
        ActionCopy => "action.copy",
        ActionDelete => "action.delete",
        EmptyTitle => "empty.title",
        EmptyDesc => "empty.desc",
        EmptyFetchRemoteAction => "empty.fetch_remote",
        BannerFetching => "banner.fetching" (fn banner_fetching(host)),
        ToastCopied => "toast.copied",
        ToastRemoteFetched => "toast.remote_fetched" (fn toast_remote_fetched(imported, host)),
        ToastRemoteFetchedWithDedup => "toast.remote_fetched_dedup" (fn toast_remote_fetched_dedup(imported, dedup, host)),
        ToastRemoteUpToDate => "toast.remote_up_to_date" (fn toast_remote_up_to_date(host)),
        ToastRemoteEmpty => "toast.remote_empty" (fn toast_remote_empty(host)),
        ToastRemoteUnavailable => "toast.remote_unavailable",
        ToastRemoteDisabled => "toast.remote_disabled",
        ToastRemoteFailed => "toast.remote_failed" (fn toast_remote_failed(host, error)),
        ToastDeleteFailed => "toast.delete_failed" (fn toast_delete_failed(error)),
        FooterHint => "footer.hint",

        // Settings tab
        SettingsTabLabel => "settings.tab",
        SettingsSectionLayout => "settings.section.layout",
        SettingsDockSideTitle => "settings.dock_side.title",
        SettingsDockSideDesc => "settings.dock_side.desc",
        DockLeft => "dock.left",
        DockRight => "dock.right",
        SettingsDefaultScopeTitle => "settings.default_scope.title",
        SettingsDefaultScopeDesc => "settings.default_scope.desc",
        SettingsMaxRowsTitle => "settings.max_rows.title",
        SettingsMaxRowsDesc => "settings.max_rows.desc",
        SettingsSectionRemote => "settings.section.remote",
        SettingsRemoteFetchTitle => "settings.remote_fetch.title",
        SettingsRemoteFetchDesc => "settings.remote_fetch.desc",
    }
}

pawsh_core::define_catalog! {
    /// Command Palette metadata translations under namespace `"cmd"`.
    pub catalog HistoryPanelCmdKey (namespace = "cmd", catalog = "cmd") {
        TogglePanelTitle => "pawsh.history.toggle_panel.title",
        TogglePanelDesc => "pawsh.history.toggle_panel.desc",
        FetchRemoteTitle => "pawsh.history.fetch_remote.title",
        FetchRemoteDesc => "pawsh.history.fetch_remote.desc",
        DockLeftTitle => "pawsh.history.dock_left.title",
        DockLeftDesc => "pawsh.history.dock_left.desc",
        DockRightTitle => "pawsh.history.dock_right.title",
        DockRightDesc => "pawsh.history.dock_right.desc",
        ToggleDockTitle => "pawsh.history.toggle_dock.title",
        ToggleDockDesc => "pawsh.history.toggle_dock.desc",
        OpenSettingsTitle => "pawsh.history.open_settings.title",
        OpenSettingsDesc => "pawsh.history.open_settings.desc",
    }
}

/// Combined bilingual bundles registered during `HistorySidePanelPlugin::init`.
pub const HISTORY_PANEL_BUNDLES: &[TranslationBundle] =
    pawsh_core::concat_bundles!(HistoryPanelKey::BUNDLES, HistoryPanelCmdKey::BUNDLES);
