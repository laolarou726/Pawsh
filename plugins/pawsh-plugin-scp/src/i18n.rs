//! English (`en`) and Simplified Chinese (`zh-CN`) translation bundles for `pawsh.scp`.

use pawsh_core::{Locale, TranslationBundle};

pub const SCP_BUNDLE_EN: TranslationBundle = TranslationBundle {
    namespace: "scp",
    locale: Locale::En,
    entries: &[
        ("scp.tab.title", "SCP Transfer"),
        (
            "scp.overlay.drop_title",
            "Drop {count} item(s) to upload via SCP",
        ),
        (
            "scp.overlay.drop_single",
            "Drop file or folder to upload via SCP",
        ),
        ("scp.overlay.target_host", "Target: {host}"),
        ("scp.overlay.target_dir", "Destination: {dir}"),
        ("scp.toast.uploading", "Uploading via SCP ({done}/{total})"),
        (
            "scp.toast.completed_scp",
            "Uploaded {count} file(s) via SCP",
        ),
        (
            "scp.toast.completed_sftp",
            "Uploaded {count} file(s) via SFTP fallback",
        ),
        ("scp.toast.cancelled", "Upload cancelled"),
        ("scp.toast.failed", "Upload failed: {error}"),
        ("scp.toast.cancel", "Cancel"),
        ("scp.toast.dismiss", "Dismiss"),
        ("scp.status.uploading", "SCP ↑ {pct}% ({done}/{total})"),
        ("scp.settings.section.general", "Drag-and-Drop SCP Uploads"),
        ("scp.settings.enabled.title", "Enable Drag-and-Drop SCP"),
        (
            "scp.settings.enabled.subtitle",
            "Upload dropped files and folders directly to SSH terminal sessions.",
        ),
        (
            "scp.settings.sftp_fallback.title",
            "Automatic SFTP Fallback",
        ),
        (
            "scp.settings.sftp_fallback.subtitle",
            "Transparently fall back to SFTP if the remote host lacks an `scp` binary.",
        ),
        ("scp.settings.status_bar.title", "Show Status Bar Progress"),
        (
            "scp.settings.status_bar.subtitle",
            "Display active SCP upload progress in the bottom status bar.",
        ),
        (
            "scp.settings.fallback_dir.title",
            "Fallback Remote Directory",
        ),
        (
            "scp.settings.fallback_dir.subtitle",
            "Used when the terminal has not reported a current working directory via OSC 7 or `pwd`.",
        ),
        ("scp.settings.fallback_dir.edit", "Edit Path"),
        ("scp.settings.fallback_dir.apply", "Save"),
        ("scp.settings.fallback_dir.cancel", "Cancel"),
        ("scp.settings.section.history", "Recent Transfers"),
        ("scp.settings.history.empty", "No recent SCP transfers yet."),
        ("scp.settings.history.clear", "Clear Log"),
        ("scp.settings.badge.scp", "SCP"),
        ("scp.settings.badge.sftp", "SFTP Fallback"),
        ("scp.settings.badge.running", "Running"),
        ("scp.settings.badge.cancelled", "Cancelled"),
        ("scp.settings.badge.failed", "Failed"),
    ],
};

pub const SCP_BUNDLE_ZH_CN: TranslationBundle = TranslationBundle {
    namespace: "scp",
    locale: Locale::ZhCn,
    entries: &[
        ("scp.tab.title", "SCP 传输"),
        (
            "scp.overlay.drop_title",
            "松开即可通过 SCP 上传 {count} 个项目",
        ),
        (
            "scp.overlay.drop_single",
            "松开即可通过 SCP 上传文件或文件夹",
        ),
        ("scp.overlay.target_host", "目标主机：{host}"),
        ("scp.overlay.target_dir", "上传目录：{dir}"),
        ("scp.toast.uploading", "正在通过 SCP 上传 ({done}/{total})"),
        ("scp.toast.completed_scp", "已通过 SCP 上传 {count} 个文件"),
        (
            "scp.toast.completed_sftp",
            "已通过 SFTP 回退上传 {count} 个文件",
        ),
        ("scp.toast.cancelled", "上传已取消"),
        ("scp.toast.failed", "上传失败：{error}"),
        ("scp.toast.cancel", "取消"),
        ("scp.toast.dismiss", "关闭"),
        ("scp.status.uploading", "SCP ↑ {pct}% ({done}/{total})"),
        ("scp.settings.section.general", "拖拽 SCP 上传"),
        ("scp.settings.enabled.title", "启用拖拽 SCP 上传"),
        (
            "scp.settings.enabled.subtitle",
            "将本地文件或文件夹直接拖拽到 SSH 终端窗格进行上传。",
        ),
        ("scp.settings.sftp_fallback.title", "自动回退至 SFTP"),
        (
            "scp.settings.sftp_fallback.subtitle",
            "当远程主机缺少 `scp` 命令时自动改用 SFTP 完成上传。",
        ),
        ("scp.settings.status_bar.title", "在状态栏显示进度"),
        (
            "scp.settings.status_bar.subtitle",
            "在底部状态栏实时显示进行中的 SCP 上传进度。",
        ),
        ("scp.settings.fallback_dir.title", "默认远程目标目录"),
        (
            "scp.settings.fallback_dir.subtitle",
            "当终端未通过 OSC 7 或 `pwd` 上报当前工作目录时使用该目录。",
        ),
        ("scp.settings.fallback_dir.edit", "修改路径"),
        ("scp.settings.fallback_dir.apply", "保存"),
        ("scp.settings.fallback_dir.cancel", "取消"),
        ("scp.settings.section.history", "最近传输记录"),
        ("scp.settings.history.empty", "暂无 SCP 传输记录。"),
        ("scp.settings.history.clear", "清空记录"),
        ("scp.settings.badge.scp", "SCP"),
        ("scp.settings.badge.sftp", "SFTP 回退"),
        ("scp.settings.badge.running", "上传中"),
        ("scp.settings.badge.cancelled", "已取消"),
        ("scp.settings.badge.failed", "失败"),
    ],
};

pub const SCP_CMD_BUNDLE_EN: TranslationBundle = TranslationBundle {
    namespace: "cmd",
    locale: Locale::En,
    entries: &[
        ("cmd.scp.toggle.title", "Toggle Drag-and-Drop SCP"),
        (
            "cmd.scp.toggle.desc",
            "Enable or disable drag-and-drop SCP uploads onto SSH panes",
        ),
        ("cmd.scp.open_settings.title", "Open SCP Transfer Settings"),
        (
            "cmd.scp.open_settings.desc",
            "Configure drag-and-drop SCP destination, SFTP fallback, and transfer history",
        ),
        ("cmd.category.SCP", "SCP"),
    ],
};

pub const SCP_CMD_BUNDLE_ZH_CN: TranslationBundle = TranslationBundle {
    namespace: "cmd",
    locale: Locale::ZhCn,
    entries: &[
        ("cmd.scp.toggle.title", "切换拖拽 SCP 上传"),
        (
            "cmd.scp.toggle.desc",
            "启用或禁用拖拽文件到 SSH 终端窗格自动 SCP 上传",
        ),
        ("cmd.scp.open_settings.title", "打开 SCP 传输设置"),
        (
            "cmd.scp.open_settings.desc",
            "配置拖拽 SCP 默认目标目录、SFTP 回退开关及传输日志",
        ),
        ("cmd.category.SCP", "SCP"),
    ],
};

pub const SCP_BUNDLES: &[TranslationBundle] = &[
    SCP_BUNDLE_EN,
    SCP_BUNDLE_ZH_CN,
    SCP_CMD_BUNDLE_EN,
    SCP_CMD_BUNDLE_ZH_CN,
];
