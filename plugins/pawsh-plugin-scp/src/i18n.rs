//! English (`en`) and Simplified Chinese (`zh-CN`) translation catalogs for `pawsh.scp`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    /// Compile-time typed translation keys for `pawsh.scp` (`scp.*` namespace).
    pub catalog ScpKey (namespace = "scp", catalog = "scp") {
        TabTitle => "tab.title",
        OverlayDropTitle => "overlay.drop_title" (fn overlay_drop_title(count)),
        OverlayDropSingle => "overlay.drop_single",
        OverlayTargetHost => "overlay.target_host" (fn overlay_target_host(host)),
        OverlayTargetDir => "overlay.target_dir" (fn overlay_target_dir(dir)),
        ToastUploading => "toast.uploading" (fn toast_uploading(done, total)),
        ToastCompleted => "toast.completed" (fn toast_completed(count)),
        ToastCompletedDirs => "toast.completed_dirs" (fn toast_completed_dirs(count)),
        ToastCancelled => "toast.cancelled",
        ToastFailed => "toast.failed" (fn toast_failed(error)),
        ToastCancel => "toast.cancel",
        ToastDismiss => "toast.dismiss",
        StatusUploading => "status.uploading" (fn status_uploading(pct, done, total)),
        SettingsSectionGeneral => "settings.section.general",
        SettingsEnabledTitle => "settings.enabled.title",
        SettingsStatusBarTitle => "settings.status_bar.title",
        SettingsFallbackDirTitle => "settings.fallback_dir.title",
        SettingsFallbackDirSubtitle => "settings.fallback_dir.subtitle",
        SettingsFallbackDirEdit => "settings.fallback_dir.edit",
        SettingsFallbackDirApply => "settings.fallback_dir.apply",
        SettingsFallbackDirCancel => "settings.fallback_dir.cancel",
        SettingsSectionHistory => "settings.section.history",
        SettingsHistoryEmpty => "settings.history.empty",
        SettingsHistoryClear => "settings.history.clear",
        SettingsBadgeSftp => "settings.badge.sftp",
        SettingsBadgeRunning => "settings.badge.running",
        SettingsBadgeCancelled => "settings.badge.cancelled",
        SettingsBadgeFailed => "settings.badge.failed",
    }
}

pawsh_core::define_catalog! {
    /// Compile-time typed command-palette translation keys for `pawsh.scp` (`cmd.*` namespace).
    /// Note: `"cmd.category.sftp"` is owned canonically by `pawsh-plugin-sftp` and not duplicated here.
    pub catalog ScpCmdKey (namespace = "cmd", catalog = "cmd") {
        ToggleTitle => "scp.toggle.title",
        ToggleDesc => "scp.toggle.desc",
        OpenSettingsTitle => "scp.open_settings.title",
        OpenSettingsDesc => "scp.open_settings.desc",
    }
}

pub const SCP_BUNDLE_EN: TranslationBundle = ScpKey::BUNDLE_EN;
pub const SCP_BUNDLE_ZH_CN: TranslationBundle = ScpKey::BUNDLE_ZH_CN;
pub const SCP_CMD_BUNDLE_EN: TranslationBundle = ScpCmdKey::BUNDLE_EN;
pub const SCP_CMD_BUNDLE_ZH_CN: TranslationBundle = ScpCmdKey::BUNDLE_ZH_CN;

pub const SCP_BUNDLES: &[TranslationBundle] =
    pawsh_core::concat_bundles!(ScpKey::BUNDLES, ScpCmdKey::BUNDLES);

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::Locale;

    #[test]
    fn scp_catalogs_are_valid_and_pluralize_cleanly() {
        pawsh_core::assert_catalog_valid!(ScpKey);
        pawsh_core::assert_catalog_valid!(ScpCmdKey);

        assert_eq!(
            ScpKey::overlay_drop_title(1usize).format_static(Locale::En),
            "Drop 1 item to upload"
        );
        assert_eq!(
            ScpKey::overlay_drop_title(3usize).format_static(Locale::En),
            "Drop 3 items to upload"
        );
        assert_eq!(
            ScpKey::overlay_drop_title(3usize).format_static(Locale::ZhCn),
            "松开上传 3 个项目"
        );
        assert_eq!(
            ScpKey::toast_completed(1usize).format_static(Locale::En),
            "Uploaded 1 file"
        );
        assert_eq!(
            ScpKey::toast_completed(4usize).format_static(Locale::En),
            "Uploaded 4 files"
        );
        assert_eq!(
            ScpKey::toast_completed_dirs(1usize).format_static(Locale::En),
            "Created 1 folder"
        );
        assert_eq!(
            ScpKey::toast_completed_dirs(2usize).format_static(Locale::En),
            "Created 2 folders"
        );

        // Canonical `cmd.category.sftp` belongs to `pawsh-plugin-sftp` only.
        for &variant in ScpCmdKey::ALL {
            assert!(!variant.key().starts_with("cmd.category."));
        }
    }
}
