//! English (`en`) and Simplified Chinese (`zh-CN`) translation catalogs for `pawsh.mux`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    /// Typed translation catalog for `"pawsh.mux"` (`mux.*` namespace).
    pub catalog MuxKey (namespace = "mux", catalog = "mux") {
        // Mode labels
        ModeTmuxCc => "mode.tmux_cc",
        ModePawshMux => "mode.pawsh_mux",

        // Status bar badge
        StatusTmuxBadge => "status.tmux_badge" (fn status_tmux_badge(session, windows, panes)),
        StatusTmuxBadgeShort => "status.tmux_badge_short" (fn status_tmux_badge_short(session)),
        StatusMuxBadge => "status.mux_badge" (fn status_mux_badge(session, clients)),
        StatusMuxBadgeShort => "status.mux_badge_short" (fn status_mux_badge_short(session)),
        StatusPaused => "status.paused",

        // Panel modal
        PanelTitle => "panel.title",
        PanelTabTmux => "panel.tab_tmux",
        PanelTabDaemon => "panel.tab_daemon",
        PanelSecTmuxAttach => "panel.sec_tmux_attach",
        PanelSecDaemonAttach => "panel.sec_daemon_attach",
        PanelSecActiveSessions => "panel.sec_active_sessions",
        PanelNoActive => "panel.no_active",
        PanelFieldSession => "panel.field_session",
        PanelPlaceholderSession => "panel.placeholder_session",
        PanelFieldSshHost => "panel.field_ssh_host",
        PanelPlaceholderSshHost => "panel.placeholder_ssh_host",
        PanelFieldEndpoint => "panel.field_endpoint",
        PanelPlaceholderEndpoint => "panel.placeholder_endpoint",
        PanelBtnAttachTmux => "panel.btn_attach_tmux",
        PanelBtnAttachMux => "panel.btn_attach_mux",
        PanelBtnDetach => "panel.btn_detach",
        PanelBtnClose => "panel.btn_close",
        PanelTooltipClose => "panel.tooltip_close",
        PanelFooterHint => "panel.footer_hint",
        PanelErrorSessionRequired => "panel.error_session_required",
        PanelErrorSessionInvalid => "panel.error_session_invalid",
        PanelInfoWindowsPanes => "panel.info_windows_panes" (fn panel_info_windows_panes(windows, panes)),
        PanelInfoClients => "panel.info_clients" (fn panel_info_clients(clients)),

        // Settings tab
        SettingsTabLabel => "settings.tab_label",
        SettingsSecTmux => "settings.sec_tmux",
        SettingsSecDaemon => "settings.sec_daemon",
        SettingsTmuxBinaryTitle => "settings.tmux_binary_title",
        SettingsSyncLayoutTitle => "settings.sync_layout_title",
        SettingsScrollbackTitle => "settings.scrollback_title",
        SettingsScrollbackKb => "settings.scrollback_kb" (fn settings_scrollback_kb(kb)),
        SettingsOpenPanel => "settings.open_panel",
        SettingsSavedProfiles => "settings.saved_profiles" (fn settings_saved_profiles(count)),
        SidebarShortName => "sidebar.short_name",
        QcTmuxMainTitle => "qc.tmux_main_title",
        QcTmuxMainSubtitle => "qc.tmux_main_subtitle",
        QcMuxMainTitle => "qc.mux_main_title",
        QcMuxMainSubtitle => "qc.mux_main_subtitle",
        MenuNewMux => "menu.new_mux",
        MenuNewMuxDesc => "menu.new_mux_desc",
    }
}

pawsh_core::define_catalog! {
    /// Command-palette translation catalog for `"pawsh.mux"` (`cmd.*` namespace).
    pub catalog MuxCmdKey (namespace = "cmd", catalog = "cmd") {
        CategoryMux => "category.mux",
        OpenPanelTitle => "pawsh.mux.open_panel.title",
        OpenPanelDesc => "pawsh.mux.open_panel.desc",
        AttachTmuxCcTitle => "pawsh.mux.attach_tmux_cc.title",
        AttachTmuxCcDesc => "pawsh.mux.attach_tmux_cc.desc",
        DetachTitle => "pawsh.mux.detach.title",
        DetachDesc => "pawsh.mux.detach.desc",
    }
}

pub const BUNDLE_EN: TranslationBundle = MuxKey::BUNDLE_EN;
pub const BUNDLE_ZH_CN: TranslationBundle = MuxKey::BUNDLE_ZH_CN;
pub const CMD_BUNDLE_EN: TranslationBundle = MuxCmdKey::BUNDLE_EN;
pub const CMD_BUNDLE_ZH_CN: TranslationBundle = MuxCmdKey::BUNDLE_ZH_CN;

pub const BUNDLES: &[TranslationBundle] =
    pawsh_core::concat_bundles!(MuxKey::BUNDLES, MuxCmdKey::BUNDLES);

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::Locale;

    #[test]
    fn catalogs_are_valid_and_format_plurals() {
        pawsh_core::assert_catalog_valid!(MuxKey);
        pawsh_core::assert_catalog_valid!(MuxCmdKey);

        assert_eq!(MuxKey::SettingsTabLabel.key(), "mux.settings.tab_label");
        assert_eq!(
            MuxKey::panel_info_windows_panes(1usize, 1usize).format_static(Locale::En),
            "1 window · 1 pane"
        );
        assert_eq!(
            MuxKey::panel_info_windows_panes(2usize, 5usize).format_static(Locale::En),
            "2 windows · 5 panes"
        );
        assert_eq!(
            MuxKey::panel_info_clients(1usize).format_static(Locale::En),
            "1 attached client"
        );
        assert_eq!(
            MuxKey::panel_info_clients(3usize).format_static(Locale::En),
            "3 attached clients"
        );
        assert_eq!(
            MuxKey::settings_saved_profiles(0usize).format_static(Locale::En),
            "0 saved mux profiles"
        );
        assert_eq!(
            MuxKey::settings_saved_profiles(1usize).format_static(Locale::En),
            "1 saved mux profile"
        );
        assert_eq!(
            MuxKey::settings_saved_profiles(2usize).format_static(Locale::ZhCn),
            "已保存 2 个复用器配置"
        );
    }
}
