//! Bilingual `en` + `zh-CN` translation bundles for `pawsh.cloud_sync`.

use pawsh_core::{Locale, TranslationBundle};

const EN: &[(&str, &str)] = &[
    ("cloud_sync.tab.label", "Cloud Sync"),
    ("cloud_sync.settings.title", "Encrypted Cloud Sync"),
    (
        "cloud_sync.settings.subtitle",
        "Zero-knowledge client-side encrypted settings sync (Argon2id + AES-256-GCM) across third-party storage providers.",
    ),
    ("cloud_sync.status.locked", "Vault Locked"),
    ("cloud_sync.status.ready", "Vault Unlocked"),
    ("cloud_sync.status.testing", "Testing connection…"),
    ("cloud_sync.status.pushing", "Encrypting & pushing…"),
    ("cloud_sync.status.pulling", "Pulling & decrypting…"),
    ("cloud_sync.status.unlocking", "Deriving key & unlocking…"),
    ("cloud_sync.status.synced", "Synced"),
    ("cloud_sync.status.conflict", "Sync Conflict"),
    ("cloud_sync.status.error", "Sync Error"),
    ("cloud_sync.action.test", "Test Connection"),
    ("cloud_sync.action.push", "Push Now"),
    ("cloud_sync.action.pull", "Pull Now"),
    ("cloud_sync.action.unlock", "Unlock Vault"),
    ("cloud_sync.action.lock", "Lock Vault"),
    ("cloud_sync.action.save_creds", "Save Encrypted"),
    ("cloud_sync.action.pull_remote", "Pull Remote"),
    ("cloud_sync.action.force_push", "Overwrite Remote"),
    ("cloud_sync.action.dismiss", "Dismiss"),
    ("cloud_sync.section.encryption", "Zero-Knowledge Encryption"),
    (
        "cloud_sync.field.passphrase",
        "Sync Passphrase (min 8 chars)",
    ),
    (
        "cloud_sync.placeholder.passphrase",
        "Enter master passphrase (never stored in config.toml)",
    ),
    ("cloud_sync.tooltip.show_secret", "Show secret"),
    ("cloud_sync.tooltip.hide_secret", "Hide secret"),
    (
        "cloud_sync.hint.vault_present",
        "Encrypted local credentials vault detected — enter your sync passphrase to unlock.",
    ),
    (
        "cloud_sync.hint.zero_knowledge",
        "All settings are compressed and encrypted locally with Argon2id + AES-256-GCM before upload. Plaintext passphrases and tokens are never saved to config.toml.",
    ),
    (
        "cloud_sync.toggle.remember_creds",
        "Store encrypted provider credentials locally",
    ),
    (
        "cloud_sync.toggle.remember_creds_desc",
        "Encrypts provider tokens with your sync passphrase in credentials.enc (mode 0600); disable to keep credentials RAM-only.",
    ),
    ("cloud_sync.section.provider", "Storage Provider"),
    ("cloud_sync.provider.github_gist", "GitHub Gist"),
    ("cloud_sync.provider.webdav", "WebDAV"),
    ("cloud_sync.provider.s3", "S3 Compatible"),
    ("cloud_sync.provider.folder", "Sync Folder"),
    (
        "cloud_sync.field.github_pat",
        "GitHub Personal Access Token (gist scope)",
    ),
    ("cloud_sync.placeholder.github_pat", "ghp_… or github_pat_…"),
    (
        "cloud_sync.field.gist_id",
        "Gist ID (optional — auto-creates private gist)",
    ),
    (
        "cloud_sync.placeholder.gist_id",
        "Leave empty to auto-create",
    ),
    ("cloud_sync.field.gist_filename", "Vault Filename"),
    ("cloud_sync.field.webdav_url", "WebDAV Endpoint URL"),
    (
        "cloud_sync.placeholder.webdav_url",
        "https://dav.example.com/remote.php/dav/files/user/Pawsh",
    ),
    ("cloud_sync.field.webdav_path", "Remote File Path"),
    ("cloud_sync.field.webdav_auth", "Authentication Mode"),
    ("cloud_sync.auth.basic", "Basic Auth"),
    ("cloud_sync.auth.bearer", "Bearer Token"),
    ("cloud_sync.field.webdav_username", "Username"),
    (
        "cloud_sync.field.webdav_password",
        "Password / App Password",
    ),
    ("cloud_sync.field.webdav_token", "Bearer Token"),
    (
        "cloud_sync.toggle.allow_http",
        "Allow insecure HTTP (trusted LAN only)",
    ),
    (
        "cloud_sync.toggle.allow_http_desc",
        "Only enable for local LAN NAS/MinIO servers without HTTPS.",
    ),
    ("cloud_sync.field.s3_endpoint", "S3 Endpoint URL"),
    (
        "cloud_sync.placeholder.s3_endpoint",
        "https://<account>.r2.cloudflarestorage.com",
    ),
    ("cloud_sync.field.s3_region", "Region"),
    ("cloud_sync.field.s3_bucket", "Bucket Name"),
    ("cloud_sync.field.s3_object_key", "Object Key"),
    ("cloud_sync.field.s3_access_key", "Access Key ID"),
    ("cloud_sync.field.s3_secret_key", "Secret Access Key"),
    ("cloud_sync.toggle.s3_path_style", "Force path-style URLs"),
    (
        "cloud_sync.toggle.s3_path_style_desc",
        "Recommended for Cloudflare R2, MinIO, Backblaze B2, and custom endpoints.",
    ),
    ("cloud_sync.field.folder_path", "Synced Folder Path"),
    (
        "cloud_sync.placeholder.folder_path",
        "e.g. C:\\Users\\you\\OneDrive\\PawshSync or ~/Library/Mobile Documents/…",
    ),
    ("cloud_sync.field.folder_filename", "Encrypted File Name"),
    ("cloud_sync.section.scopes", "Sync Scopes & Automation"),
    ("cloud_sync.scope.core", "Core & Terminal Settings"),
    (
        "cloud_sync.scope.core_desc",
        "Fonts, cursor, scrollback, copy/paste, locale, and window preferences.",
    ),
    ("cloud_sync.scope.appearance", "Appearance & Custom Themes"),
    (
        "cloud_sync.scope.appearance_desc",
        "Active theme, acrylic effects, motion, minimap, status bar, and custom themes/*.toml.",
    ),
    ("cloud_sync.scope.plugins", "Plugins & SSH Host Metadata"),
    (
        "cloud_sync.scope.plugins_desc",
        "Enabled plugins, SSH host entries (passwords remain in OS vault), tab groups, rules, and notifications.",
    ),
    (
        "cloud_sync.toggle.auto_sync",
        "Auto-push on settings change",
    ),
    (
        "cloud_sync.toggle.auto_sync_desc",
        "Automatically encrypts and pushes after settings change while the vault is unlocked.",
    ),
    (
        "cloud_sync.conflict.banner",
        "Remote vault changed on {device} (rev {rev}, {time}). Choose whether to pull remote settings or overwrite remote.",
    ),
    ("cloud_sync.meta.last_sync", "Last sync: {time} (rev {rev})"),
    ("cloud_sync.meta.never_synced", "Never synced yet"),
];

const ZH_CN: &[(&str, &str)] = &[
    ("cloud_sync.tab.label", "云端同步"),
    ("cloud_sync.settings.title", "加密云端同步"),
    (
        "cloud_sync.settings.subtitle",
        "基于零知识客户端加密（Argon2id + AES-256-GCM）的第三方云端配置同步。",
    ),
    ("cloud_sync.status.locked", "保险库已锁定"),
    ("cloud_sync.status.ready", "保险库已解锁"),
    ("cloud_sync.status.testing", "正在测试连接…"),
    ("cloud_sync.status.pushing", "正在加密并推送…"),
    ("cloud_sync.status.pulling", "正在拉取并解密…"),
    ("cloud_sync.status.unlocking", "正在派生密钥并解锁…"),
    ("cloud_sync.status.synced", "已同步"),
    ("cloud_sync.status.conflict", "同步冲突"),
    ("cloud_sync.status.error", "同步失败"),
    ("cloud_sync.action.test", "测试连接"),
    ("cloud_sync.action.push", "立即推送"),
    ("cloud_sync.action.pull", "立即拉取"),
    ("cloud_sync.action.unlock", "解锁保险库"),
    ("cloud_sync.action.lock", "锁定保险库"),
    ("cloud_sync.action.save_creds", "加密保存凭据"),
    ("cloud_sync.action.pull_remote", "拉取远端配置"),
    ("cloud_sync.action.force_push", "覆盖远端配置"),
    ("cloud_sync.action.dismiss", "忽略"),
    ("cloud_sync.section.encryption", "零知识端到端加密"),
    ("cloud_sync.field.passphrase", "同步主口令（至少 8 位）"),
    (
        "cloud_sync.placeholder.passphrase",
        "输入加密主口令（绝不会以明文写入 config.toml）",
    ),
    ("cloud_sync.tooltip.show_secret", "显示密钥"),
    ("cloud_sync.tooltip.hide_secret", "隐藏密钥"),
    (
        "cloud_sync.hint.vault_present",
        "检测到本地加密凭据保险库——输入同步主口令即可一键解锁并恢复凭据。",
    ),
    (
        "cloud_sync.hint.zero_knowledge",
        "所有配置在上传前均在本地压缩并使用 Argon2id + AES-256-GCM 加密。明文口令与令牌永不写入 config.toml。",
    ),
    (
        "cloud_sync.toggle.remember_creds",
        "在本地加密保存服务商凭据",
    ),
    (
        "cloud_sync.toggle.remember_creds_desc",
        "使用主口令加密服务商令牌并保存至 credentials.enc（0600 权限）；关闭则仅驻留内存。",
    ),
    ("cloud_sync.section.provider", "第三方同步服务商"),
    ("cloud_sync.provider.github_gist", "GitHub Gist"),
    ("cloud_sync.provider.webdav", "WebDAV"),
    ("cloud_sync.provider.s3", "S3 兼容存储"),
    ("cloud_sync.provider.folder", "同步文件夹"),
    (
        "cloud_sync.field.github_pat",
        "GitHub 个人访问令牌（需 gist 权限）",
    ),
    ("cloud_sync.placeholder.github_pat", "ghp_… 或 github_pat_…"),
    (
        "cloud_sync.field.gist_id",
        "Gist ID（可选——留空将自动创建私有 Gist）",
    ),
    ("cloud_sync.placeholder.gist_id", "留空自动创建私有 Gist"),
    ("cloud_sync.field.gist_filename", "同步文件名"),
    ("cloud_sync.field.webdav_url", "WebDAV 服务地址"),
    (
        "cloud_sync.placeholder.webdav_url",
        "https://dav.jianguoyun.com/dav/Pawsh",
    ),
    ("cloud_sync.field.webdav_path", "远端文件路径"),
    ("cloud_sync.field.webdav_auth", "认证方式"),
    ("cloud_sync.auth.basic", "Basic 认证"),
    ("cloud_sync.auth.bearer", "Bearer 令牌"),
    ("cloud_sync.field.webdav_username", "用户名"),
    ("cloud_sync.field.webdav_password", "密码 / 应用专用密码"),
    ("cloud_sync.field.webdav_token", "Bearer 令牌"),
    (
        "cloud_sync.toggle.allow_http",
        "允许不安全的 HTTP（仅限可信局域网）",
    ),
    (
        "cloud_sync.toggle.allow_http_desc",
        "仅建议为无 HTTPS 的内网 NAS / MinIO 开启。",
    ),
    ("cloud_sync.field.s3_endpoint", "S3 端点 URL"),
    (
        "cloud_sync.placeholder.s3_endpoint",
        "https://<account>.r2.cloudflarestorage.com",
    ),
    ("cloud_sync.field.s3_region", "区域 (Region)"),
    ("cloud_sync.field.s3_bucket", "存储桶名称 (Bucket)"),
    ("cloud_sync.field.s3_object_key", "对象路径 (Key)"),
    ("cloud_sync.field.s3_access_key", "Access Key ID"),
    ("cloud_sync.field.s3_secret_key", "Secret Access Key"),
    ("cloud_sync.toggle.s3_path_style", "强制使用 Path-Style URL"),
    (
        "cloud_sync.toggle.s3_path_style_desc",
        "推荐用于 Cloudflare R2、MinIO、Backblaze B2 及自定义端点。",
    ),
    ("cloud_sync.field.folder_path", "本地 / 网盘同步文件夹路径"),
    (
        "cloud_sync.placeholder.folder_path",
        "例如 OneDrive、iCloud Drive、Dropbox 或 Syncthing 同步目录",
    ),
    ("cloud_sync.field.folder_filename", "加密文件名"),
    ("cloud_sync.section.scopes", "同步范围与自动化"),
    ("cloud_sync.scope.core", "核心与终端设置"),
    (
        "cloud_sync.scope.core_desc",
        "字体、光标、滚屏历史、复制粘贴、界面语言与窗口偏好。",
    ),
    ("cloud_sync.scope.appearance", "外观与自定义主题"),
    (
        "cloud_sync.scope.appearance_desc",
        "当前主题、亚克力背景、动效、小地图、状态栏及自定义 themes/*.toml。",
    ),
    ("cloud_sync.scope.plugins", "插件与 SSH 主机列表"),
    (
        "cloud_sync.scope.plugins_desc",
        "插件启用状态、SSH 主机配置（密码仅存于系统密钥链）、标签分组、高亮规则与通知。",
    ),
    ("cloud_sync.toggle.auto_sync", "配置修改后自动推送"),
    (
        "cloud_sync.toggle.auto_sync_desc",
        "保险库解锁状态下，修改配置后自动防抖加密并推送至远端。",
    ),
    (
        "cloud_sync.conflict.banner",
        "远端配置已由 {device} 更新（版本 {rev}，{time}）。请选择拉取远端配置或强制覆盖远端。",
    ),
    (
        "cloud_sync.meta.last_sync",
        "上次同步：{time}（版本 {rev}）",
    ),
    ("cloud_sync.meta.never_synced", "尚未同步"),
];

const CMD_EN: &[(&str, &str)] = &[
    ("cloud_sync.push.title", "Cloud Sync: Push Settings Now"),
    (
        "cloud_sync.push.desc",
        "Encrypt and upload Pawsh settings to the configured cloud sync provider",
    ),
    ("cloud_sync.pull.title", "Cloud Sync: Pull Settings Now"),
    (
        "cloud_sync.pull.desc",
        "Download, decrypt, and live-apply Pawsh settings from the cloud sync provider",
    ),
    ("cloud_sync.open_settings.title", "Open Cloud Sync Settings"),
    (
        "cloud_sync.open_settings.desc",
        "Configure zero-knowledge encrypted settings sync providers and passphrase",
    ),
];

const CMD_ZH_CN: &[(&str, &str)] = &[
    ("cloud_sync.push.title", "云端同步：立即推送配置"),
    (
        "cloud_sync.push.desc",
        "将当前 Pawsh 配置加密并上传至已配置的第三方同步服务商",
    ),
    ("cloud_sync.pull.title", "云端同步：立即拉取配置"),
    (
        "cloud_sync.pull.desc",
        "从第三方同步服务商拉取、解密并即时应用 Pawsh 配置",
    ),
    ("cloud_sync.open_settings.title", "打开云端同步设置"),
    (
        "cloud_sync.open_settings.desc",
        "配置零知识加密云端同步服务商、加密主口令与同步范围",
    ),
];

pub const BUNDLES: &[TranslationBundle] = &[
    TranslationBundle::new("cloud_sync", Locale::En, EN),
    TranslationBundle::new("cloud_sync", Locale::ZhCn, ZH_CN),
    TranslationBundle::new("cmd", Locale::En, CMD_EN),
    TranslationBundle::new("cmd", Locale::ZhCn, CMD_ZH_CN),
];

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn en_and_zh_cn_have_exact_key_parity_and_resolve() {
        let en_keys: BTreeSet<&str> = EN.iter().map(|(k, _)| *k).collect();
        let zh_keys: BTreeSet<&str> = ZH_CN.iter().map(|(k, _)| *k).collect();
        assert_eq!(en_keys.len(), EN.len(), "duplicate EN keys");
        assert_eq!(zh_keys.len(), ZH_CN.len(), "duplicate zh-CN keys");
        assert_eq!(en_keys, zh_keys, "EN and zh-CN key mismatch");

        let cmd_en: BTreeSet<&str> = CMD_EN.iter().map(|(k, _)| *k).collect();
        let cmd_zh: BTreeSet<&str> = CMD_ZH_CN.iter().map(|(k, _)| *k).collect();
        assert_eq!(cmd_en.len(), CMD_EN.len(), "duplicate CMD_EN keys");
        assert_eq!(cmd_zh.len(), CMD_ZH_CN.len(), "duplicate CMD_ZH_CN keys");
        assert_eq!(cmd_en, cmd_zh, "CMD EN and zh-CN key mismatch");

        let reg = pawsh_core::I18nRegistry::new();
        reg.register_bundles(&pawsh_core::PluginId::new("pawsh.cloud_sync"), BUNDLES);
        let en_snap = reg.snapshot();
        assert_eq!(en_snap.t("cloud_sync.tab.label"), "Cloud Sync");
        assert_eq!(
            en_snap.t("cmd.cloud_sync.push.title"),
            "Cloud Sync: Push Settings Now"
        );
        reg.set_locale(Locale::ZhCn);
        let zh_snap = reg.snapshot();
        assert_eq!(zh_snap.t("cloud_sync.tab.label"), "云端同步");
        assert_eq!(
            zh_snap.t("cmd.cloud_sync.push.title"),
            "云端同步：立即推送配置"
        );
    }
}
