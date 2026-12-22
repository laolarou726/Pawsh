//! English (`en`) and Simplified Chinese (`zh-CN`) translation catalogs for `pawsh.scp`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    /// Compile-time typed translation keys for `pawsh.scp` (`scp.*` namespace).
    pub catalog ScpKey (namespace = "scp") {
        TabTitle => "tab.title" {
            en: "Drag & Drop Transfer",
            zh_cn: "拖拽传输",
        },
        OverlayDropTitle => "overlay.drop_title" (fn overlay_drop_title(count)) {
            en: "Drop {count, plural, one {# item} other {# items}} to upload via SFTP",
            zh_cn: "松开即可通过 SFTP 上传 {count} 个项目",
        },
        OverlayDropSingle => "overlay.drop_single" {
            en: "Drop file or folder to upload via SFTP",
            zh_cn: "松开即可通过 SFTP 上传文件或文件夹",
        },
        OverlayTargetHost => "overlay.target_host" (fn overlay_target_host(host)) {
            en: "Target: {host}",
            zh_cn: "目标主机：{host}",
        },
        OverlayTargetDir => "overlay.target_dir" (fn overlay_target_dir(dir)) {
            en: "Destination: {dir}",
            zh_cn: "上传目录：{dir}",
        },
        ToastUploading => "toast.uploading" (fn toast_uploading(done, total)) {
            en: "Uploading via SFTP ({done}/{total})",
            zh_cn: "正在通过 SFTP 上传 ({done}/{total})",
        },
        ToastCompleted => "toast.completed" (fn toast_completed(count)) {
            en: "Uploaded {count, plural, one {# file} other {# files}} via SFTP",
            zh_cn: "已通过 SFTP 上传 {count} 个文件",
        },
        ToastCompletedDirs => "toast.completed_dirs" (fn toast_completed_dirs(count)) {
            en: "Created {count, plural, one {# folder} other {# folders}} via SFTP",
            zh_cn: "已通过 SFTP 创建 {count} 个文件夹",
        },
        ToastCancelled => "toast.cancelled" {
            en: "Upload cancelled",
            zh_cn: "上传已取消",
        },
        ToastFailed => "toast.failed" (fn toast_failed(error)) {
            en: "Upload failed: {error}",
            zh_cn: "上传失败：{error}",
        },
        ToastCancel => "toast.cancel" {
            en: "Cancel",
            zh_cn: "取消",
        },
        ToastDismiss => "toast.dismiss" {
            en: "Dismiss",
            zh_cn: "关闭",
        },
        StatusUploading => "status.uploading" (fn status_uploading(pct, done, total)) {
            en: "SFTP ↑ {pct}% ({done}/{total})",
            zh_cn: "SFTP ↑ {pct}% ({done}/{total})",
        },
        SettingsSectionGeneral => "settings.section.general" {
            en: "Drag-and-Drop SFTP Uploads",
            zh_cn: "拖拽 SFTP 上传",
        },
        SettingsEnabledTitle => "settings.enabled.title" {
            en: "Enable Drag-and-Drop SFTP",
            zh_cn: "启用拖拽 SFTP 上传",
        },
        SettingsStatusBarTitle => "settings.status_bar.title" {
            en: "Show Status Bar Progress",
            zh_cn: "在状态栏显示进度",
        },
        SettingsFallbackDirTitle => "settings.fallback_dir.title" {
            en: "Fallback Remote Directory",
            zh_cn: "默认远程目标目录",
        },
        SettingsFallbackDirSubtitle => "settings.fallback_dir.subtitle" {
            en: "Used when OSC 7 CWD is unavailable.",
            zh_cn: "终端未上报 OSC 7 目录时使用。",
        },
        SettingsFallbackDirEdit => "settings.fallback_dir.edit" {
            en: "Edit Path",
            zh_cn: "修改路径",
        },
        SettingsFallbackDirApply => "settings.fallback_dir.apply" {
            en: "Save",
            zh_cn: "保存",
        },
        SettingsFallbackDirCancel => "settings.fallback_dir.cancel" {
            en: "Cancel",
            zh_cn: "取消",
        },
        SettingsSectionHistory => "settings.section.history" {
            en: "Recent Transfers",
            zh_cn: "最近传输记录",
        },
        SettingsHistoryEmpty => "settings.history.empty" {
            en: "No recent SFTP uploads yet.",
            zh_cn: "暂无 SFTP 上传记录。",
        },
        SettingsHistoryClear => "settings.history.clear" {
            en: "Clear Log",
            zh_cn: "清空记录",
        },
        SettingsBadgeSftp => "settings.badge.sftp" {
            en: "SFTP",
            zh_cn: "SFTP",
        },
        SettingsBadgeRunning => "settings.badge.running" {
            en: "Running",
            zh_cn: "上传中",
        },
        SettingsBadgeCancelled => "settings.badge.cancelled" {
            en: "Cancelled",
            zh_cn: "已取消",
        },
        SettingsBadgeFailed => "settings.badge.failed" {
            en: "Failed",
            zh_cn: "失败",
        },
    }
}

pawsh_core::define_catalog! {
    /// Compile-time typed command-palette translation keys for `pawsh.scp` (`cmd.*` namespace).
    /// Note: `"cmd.category.sftp"` is owned canonically by `pawsh-plugin-sftp` and not duplicated here.
    pub catalog ScpCmdKey (namespace = "cmd") {
        ToggleTitle => "scp.toggle.title" {
            en: "Toggle Drag-and-Drop SFTP",
            zh_cn: "切换拖拽 SFTP 上传",
        },
        ToggleDesc => "scp.toggle.desc" {
            en: "Enable or disable drag-and-drop SFTP uploads onto SSH panes",
            zh_cn: "启用或禁用拖拽文件到 SSH 终端窗格自动 SFTP 上传",
        },
        OpenSettingsTitle => "scp.open_settings.title" {
            en: "Open Drag-and-Drop Transfer Settings",
            zh_cn: "打开拖拽传输设置",
        },
        OpenSettingsDesc => "scp.open_settings.desc" {
            en: "Configure drag-and-drop SFTP destination, status bar progress, and transfer history",
            zh_cn: "配置拖拽 SFTP 默认目标目录、状态栏进度开关及传输日志",
        },
    }
}

pub const SCP_BUNDLE_EN: TranslationBundle = ScpKey::BUNDLE_EN;
pub const SCP_BUNDLE_ZH_CN: TranslationBundle = ScpKey::BUNDLE_ZH_CN;
pub const SCP_CMD_BUNDLE_EN: TranslationBundle = ScpCmdKey::BUNDLE_EN;
pub const SCP_CMD_BUNDLE_ZH_CN: TranslationBundle = ScpCmdKey::BUNDLE_ZH_CN;

pub const SCP_BUNDLES: &[TranslationBundle] = &[
    SCP_BUNDLE_EN,
    SCP_BUNDLE_ZH_CN,
    SCP_CMD_BUNDLE_EN,
    SCP_CMD_BUNDLE_ZH_CN,
];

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
            "Drop 1 item to upload via SFTP"
        );
        assert_eq!(
            ScpKey::overlay_drop_title(3usize).format_static(Locale::En),
            "Drop 3 items to upload via SFTP"
        );
        assert_eq!(
            ScpKey::overlay_drop_title(3usize).format_static(Locale::ZhCn),
            "松开即可通过 SFTP 上传 3 个项目"
        );
        assert_eq!(
            ScpKey::toast_completed(1usize).format_static(Locale::En),
            "Uploaded 1 file via SFTP"
        );
        assert_eq!(
            ScpKey::toast_completed(4usize).format_static(Locale::En),
            "Uploaded 4 files via SFTP"
        );
        assert_eq!(
            ScpKey::toast_completed_dirs(1usize).format_static(Locale::En),
            "Created 1 folder via SFTP"
        );
        assert_eq!(
            ScpKey::toast_completed_dirs(2usize).format_static(Locale::En),
            "Created 2 folders via SFTP"
        );

        // Canonical `cmd.category.sftp` belongs to `pawsh-plugin-sftp` only.
        for &variant in ScpCmdKey::ALL {
            assert!(!variant.key().starts_with("cmd.category."));
        }
    }
}
