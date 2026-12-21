//! Bilingual `en` + `zh-CN` translation bundles for `pawsh.cloud_sync`.

use pawsh_core::{Locale, TranslationBundle};

const EN: &[(&str, &str)] = &[
    ("cloud_sync.tab.label", "Cloud Sync"),
    ("cloud_sync.settings.title", "Encrypted Cloud & Vault Sync"),
    (
        "cloud_sync.settings.subtitle",
        "Zero-knowledge client-side encrypted settings, credential vault, conflict merge, revision history, and team vaults (Argon2id + HKDF-SHA256 + AEAD).",
    ),
    ("cloud_sync.status.locked", "Vault Locked"),
    ("cloud_sync.status.ready", "Vault Unlocked"),
    ("cloud_sync.status.testing", "Testing connection…"),
    ("cloud_sync.status.pushing", "Encrypting & pushing…"),
    ("cloud_sync.status.pulling", "Pulling & decrypting…"),
    ("cloud_sync.status.unlocking", "Deriving key & unlocking…"),
    ("cloud_sync.status.merging", "Applying merged resolution…"),
    (
        "cloud_sync.status.rolling_back",
        "Creating backup & rolling back…",
    ),
    ("cloud_sync.status.team_syncing", "Syncing team vault…"),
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
    (
        "cloud_sync.action.resolve_conflicts",
        "Review & Merge Conflicts…",
    ),
    ("cloud_sync.action.open_history", "Revision History…"),
    ("cloud_sync.action.create_checkpoint", "Save Snapshot"),
    ("cloud_sync.action.close", "Close"),
    ("cloud_sync.action.cancel", "Cancel"),
    ("cloud_sync.action.save", "Save"),
    ("cloud_sync.section.encryption", "Zero-Knowledge Encryption"),
    (
        "cloud_sync.field.passphrase",
        "Sync Passphrase (min 8 chars)",
    ),
    (
        "cloud_sync.placeholder.passphrase",
        "Enter master passphrase (never stored in config.toml)",
    ),
    ("cloud_sync.field.cipher", "AEAD Cipher"),
    ("cloud_sync.cipher.aes256gcm", "AES-256-GCM"),
    ("cloud_sync.cipher.chacha20", "ChaCha20-Poly1305"),
    ("cloud_sync.field.kdf_profile", "Argon2id Strength"),
    ("cloud_sync.kdf.interactive", "Interactive (64 MiB)"),
    ("cloud_sync.kdf.sensitive", "Sensitive (128 MiB)"),
    ("cloud_sync.tooltip.show_secret", "Show secret"),
    ("cloud_sync.tooltip.hide_secret", "Hide secret"),
    (
        "cloud_sync.hint.vault_present",
        "Encrypted local credentials vault detected — enter your sync passphrase to unlock.",
    ),
    (
        "cloud_sync.hint.zero_knowledge",
        "All settings and vault secrets are compressed and encrypted locally with Argon2id + HKDF-SHA256 + AEAD before upload. Plaintext passphrases and credentials are never written to config.toml or sync staging files.",
    ),
    (
        "cloud_sync.toggle.remember_creds",
        "Store encrypted provider & team credentials locally",
    ),
    (
        "cloud_sync.toggle.remember_creds_desc",
        "Encrypts provider tokens and team vault passphrases with your master passphrase in credentials.enc (mode 0600); disable to keep RAM-only.",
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
        "Enabled plugins, SSH host entries, tab groups, rules, and notifications.",
    ),
    (
        "cloud_sync.section.vault",
        "Encrypted Credential & Snippet Vault (Opt-In)",
    ),
    (
        "cloud_sync.scope.encrypted_vault",
        "Enable End-to-End Encrypted Vault Sync",
    ),
    (
        "cloud_sync.scope.encrypted_vault_desc",
        "Opt-in zero-knowledge vault using domain-separated HKDF-SHA256 per-scope keys and AEAD AAD binding.",
    ),
    (
        "cloud_sync.scope.vault_ssh_creds",
        "SSH Credentials & Key Passphrases",
    ),
    (
        "cloud_sync.scope.vault_ssh_creds_desc",
        "Reads from and writes to the OS Credential Store strictly in zeroized memory buffers (never staged unencrypted).",
    ),
    (
        "cloud_sync.scope.vault_ssh_keys",
        "SSH Private & Public Key Pairs (Opt-In)",
    ),
    (
        "cloud_sync.scope.vault_ssh_keys_desc",
        "Syncs ~/.ssh private/public key files inside the E2E encrypted vault with strict 0600 permissions on restore.",
    ),
    (
        "cloud_sync.scope.vault_plugin_scopes",
        "Snippets, Triggers & Registered Plugin Scopes",
    ),
    (
        "cloud_sync.scope.vault_plugin_scopes_desc",
        "Syncs active SyncContributor scopes (e.g. snippets, triggers) with independent per-scope encryption keys.",
    ),
    (
        "cloud_sync.vault.contributors_active",
        "Active Sync Contributors ({count})",
    ),
    (
        "cloud_sync.vault.contributors_none",
        "No external SyncContributor plugins registered yet",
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
        "Remote vault changed on {device} (rev {rev}, {time}). Review field-level diffs to merge, pull remote, or overwrite remote.",
    ),
    ("cloud_sync.conflict.modal.title", "Resolve Sync Conflicts"),
    (
        "cloud_sync.conflict.modal.subtitle",
        "{vault} · Remote rev {rev} from {device} ({time}) · {count} conflicts ({auto} auto-merged)",
    ),
    ("cloud_sync.conflict.accept_all_local", "Accept All Local"),
    ("cloud_sync.conflict.accept_all_remote", "Accept All Remote"),
    (
        "cloud_sync.conflict.apply_merged",
        "Apply Merged Resolution",
    ),
    ("cloud_sync.conflict.use_local", "Use Local"),
    ("cloud_sync.conflict.use_remote", "Use Remote"),
    ("cloud_sync.conflict.local_col", "Local Value"),
    ("cloud_sync.conflict.remote_col", "Remote Value"),
    ("cloud_sync.conflict.secret_badge", "SECRET"),
    ("cloud_sync.conflict.reveal", "Reveal"),
    ("cloud_sync.conflict.hide", "Hide"),
    ("cloud_sync.conflict.filter_all", "All ({count})"),
    ("cloud_sync.conflict.cat.settings", "Settings"),
    ("cloud_sync.conflict.cat.ssh_host", "SSH Host"),
    ("cloud_sync.conflict.cat.ssh_tunnel", "SSH Tunnel"),
    ("cloud_sync.conflict.cat.credential", "Credential"),
    ("cloud_sync.conflict.cat.ssh_key", "SSH Key"),
    ("cloud_sync.conflict.cat.snippet", "Snippet"),
    ("cloud_sync.conflict.cat.trigger", "Trigger"),
    ("cloud_sync.conflict.cat.theme", "Theme"),
    ("cloud_sync.conflict.cat.plugin_scope", "Plugin Scope"),
    (
        "cloud_sync.conflict.empty",
        "No field-level conflicts detected — you can safely apply or close.",
    ),
    (
        "cloud_sync.conflict.summary_footer",
        "Selected: {local} Local · {remote} Remote",
    ),
    ("cloud_sync.section.history", "Snapshot Revision History"),
    (
        "cloud_sync.history.summary",
        "{count} encrypted snapshots stored locally (max {max}). Rollback always creates a safety backup first.",
    ),
    (
        "cloud_sync.history.modal.title",
        "Revision History & Safe Rollback",
    ),
    (
        "cloud_sync.history.modal.subtitle",
        "Vault: {vault} · {count} bounded encrypted snapshots",
    ),
    (
        "cloud_sync.history.empty",
        "No encrypted snapshots recorded yet. Push, pull, or click Save Snapshot to create one.",
    ),
    ("cloud_sync.history.inspect", "Inspect"),
    ("cloud_sync.history.rollback", "Rollback"),
    (
        "cloud_sync.history.confirm_rollback",
        "Confirm Safe Rollback",
    ),
    (
        "cloud_sync.history.rollback_warning",
        "Rolling back to rev {rev} ({time}) will automatically create a Pre-Rollback Backup snapshot of your current state first.",
    ),
    (
        "cloud_sync.history.inspected_title",
        "Inspected Snapshot Preview",
    ),
    (
        "cloud_sync.history.item_counts",
        "Sections: {sections} · Hosts: {hosts} · Tunnels: {tunnels} · Creds: {creds} · Keys: {keys} · Scopes: {scopes}",
    ),
    ("cloud_sync.history.hash_label", "SHA-256: {hash}"),
    ("cloud_sync.history.reason.pre_push", "Pre-Push"),
    ("cloud_sync.history.reason.post_push", "Push"),
    ("cloud_sync.history.reason.pre_pull", "Pre-Pull"),
    ("cloud_sync.history.reason.post_pull", "Pull"),
    ("cloud_sync.history.reason.pre_merge", "Pre-Merge"),
    ("cloud_sync.history.reason.pre_rollback", "Safety Backup"),
    ("cloud_sync.history.reason.manual", "Checkpoint"),
    ("cloud_sync.section.team_vaults", "Shared Team Vaults"),
    (
        "cloud_sync.team.subtitle",
        "Configure isolated team namespaces (team/<vault_id>) with independent Argon2id passphrases and Read-Only / Read-Write access policies.",
    ),
    ("cloud_sync.team.add", "Create / Join Team Vault"),
    (
        "cloud_sync.team.empty",
        "No team vaults configured yet. Add a shared team vault to sync team hosts, PROD/STAGING/DEV tags, tunnels, and snippets.",
    ),
    ("cloud_sync.team.role.read_only", "Read-Only"),
    ("cloud_sync.team.role.read_write", "Read-Write"),
    ("cloud_sync.team.switch_to_rw", "Switch to Read-Write"),
    ("cloud_sync.team.switch_to_ro", "Switch to Read-Only"),
    ("cloud_sync.team.unlocked", "Unlocked"),
    ("cloud_sync.team.locked", "Locked"),
    ("cloud_sync.team.unlock", "Unlock"),
    ("cloud_sync.team.lock", "Lock"),
    ("cloud_sync.team.pull", "Pull"),
    ("cloud_sync.team.push", "Push"),
    ("cloud_sync.team.history", "History"),
    ("cloud_sync.team.configure", "Configure"),
    ("cloud_sync.team.remove", "Remove"),
    (
        "cloud_sync.team.readonly_push_blocked",
        "Read-Only role: pushes blocked by policy",
    ),
    (
        "cloud_sync.team.readonly_items_badge",
        "{count} Read-Only Team Items",
    ),
    ("cloud_sync.team.synced_items_badge", "{count} Team Items"),
    ("cloud_sync.team.cat.hosts", "Shared Hosts"),
    (
        "cloud_sync.team.cat.env_tags",
        "Env Tags (PROD/STAGING/DEV)",
    ),
    ("cloud_sync.team.cat.tunnels", "SSH Tunnels"),
    ("cloud_sync.team.cat.snippets", "Snippets"),
    ("cloud_sync.team.cat.credentials", "Shared Credentials"),
    (
        "cloud_sync.team.editor.title_new",
        "Create / Join Team Vault",
    ),
    ("cloud_sync.team.editor.title_edit", "Configure Team Vault"),
    (
        "cloud_sync.team.editor.subtitle",
        "Uses isolated namespace team/<vault_id> and independent Argon2id key derivation.",
    ),
    ("cloud_sync.team.field.name", "Team Vault Name"),
    ("cloud_sync.team.placeholder.name", "e.g. SRE Platform Team"),
    (
        "cloud_sync.team.field.vault_id",
        "Team Vault ID (namespace slug)",
    ),
    (
        "cloud_sync.team.placeholder.vault_id",
        "e.g. sre-prod (paste ID to join existing)",
    ),
    (
        "cloud_sync.team.field.passphrase",
        "Team Shared Passphrase (min 8 chars)",
    ),
    (
        "cloud_sync.team.placeholder.passphrase",
        "Independent team encryption key (never stored in config.toml)",
    ),
    ("cloud_sync.team.field.role", "Access Policy / Role"),
    ("cloud_sync.team.field.categories", "Synced Team Categories"),
    (
        "cloud_sync.team.field.folder_override",
        "Optional Folder Override (Sync Folder provider)",
    ),
    (
        "cloud_sync.team.placeholder.folder_override",
        "Leave empty to inherit personal folder",
    ),
    (
        "cloud_sync.team.field.gist_override",
        "Optional Shared Gist ID (GitHub Gist provider)",
    ),
    (
        "cloud_sync.team.placeholder.gist_override",
        "Leave empty to inherit personal gist",
    ),
    (
        "cloud_sync.team.unlock_placeholder",
        "Enter team passphrase…",
    ),
    ("cloud_sync.meta.last_sync", "Last sync: {time} (rev {rev})"),
    ("cloud_sync.meta.never_synced", "Never synced yet"),
];

const ZH_CN: &[(&str, &str)] = &[
    ("cloud_sync.tab.label", "云端同步"),
    ("cloud_sync.settings.title", "加密云端与保险库同步"),
    (
        "cloud_sync.settings.subtitle",
        "基于零知识客户端加密（Argon2id + HKDF-SHA256 + AEAD）的配置、凭据保险库、冲突合并、历史快照回滚与团队保险库同步。",
    ),
    ("cloud_sync.status.locked", "保险库已锁定"),
    ("cloud_sync.status.ready", "保险库已解锁"),
    ("cloud_sync.status.testing", "正在测试连接…"),
    ("cloud_sync.status.pushing", "正在加密并推送…"),
    ("cloud_sync.status.pulling", "正在拉取并解密…"),
    ("cloud_sync.status.unlocking", "正在派生密钥并解锁…"),
    ("cloud_sync.status.merging", "正在应用合并结果…"),
    ("cloud_sync.status.rolling_back", "正在创建安全备份并回滚…"),
    ("cloud_sync.status.team_syncing", "正在同步团队保险库…"),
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
    ("cloud_sync.action.resolve_conflicts", "查看差异并合并冲突…"),
    ("cloud_sync.action.open_history", "版本历史与回滚…"),
    ("cloud_sync.action.create_checkpoint", "创建快照"),
    ("cloud_sync.action.close", "关闭"),
    ("cloud_sync.action.cancel", "取消"),
    ("cloud_sync.action.save", "保存"),
    ("cloud_sync.section.encryption", "零知识端到端加密"),
    ("cloud_sync.field.passphrase", "同步主口令（至少 8 位）"),
    (
        "cloud_sync.placeholder.passphrase",
        "输入加密主口令（绝不会以明文写入 config.toml）",
    ),
    ("cloud_sync.field.cipher", "AEAD 加密算法"),
    ("cloud_sync.cipher.aes256gcm", "AES-256-GCM"),
    ("cloud_sync.cipher.chacha20", "ChaCha20-Poly1305"),
    ("cloud_sync.field.kdf_profile", "Argon2id 派生强度"),
    ("cloud_sync.kdf.interactive", "标准交互（64 MiB）"),
    ("cloud_sync.kdf.sensitive", "高强度敏感（128 MiB）"),
    ("cloud_sync.tooltip.show_secret", "显示密钥"),
    ("cloud_sync.tooltip.hide_secret", "隐藏密钥"),
    (
        "cloud_sync.hint.vault_present",
        "检测到本地加密凭据保险库——输入同步主口令即可一键解锁并恢复凭据。",
    ),
    (
        "cloud_sync.hint.zero_knowledge",
        "所有配置与保险库密钥在上传前均在本地压缩并使用 Argon2id + HKDF-SHA256 + AEAD 加密。明文口令与凭据永不写入 config.toml 或暂存文件。",
    ),
    (
        "cloud_sync.toggle.remember_creds",
        "在本地加密保存服务商与团队凭据",
    ),
    (
        "cloud_sync.toggle.remember_creds_desc",
        "使用主口令加密服务商令牌与团队口令并保存至 credentials.enc（0600 权限）；关闭则仅驻留内存。",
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
        "插件启用状态、SSH 主机配置、标签分组、高亮规则与通知。",
    ),
    (
        "cloud_sync.section.vault",
        "加密凭据与片段保险库（可选启用）",
    ),
    (
        "cloud_sync.scope.encrypted_vault",
        "启用端到端加密保险库同步",
    ),
    (
        "cloud_sync.scope.encrypted_vault_desc",
        "按需启用的零知识保险库，为每个同步域派生独立 HKDF-SHA256 子密钥并严格绑定 AAD。",
    ),
    ("cloud_sync.scope.vault_ssh_creds", "SSH 凭据与密钥口令"),
    (
        "cloud_sync.scope.vault_ssh_creds_desc",
        "仅在清零保护的内存缓冲区中与系统凭据库交互（绝不落盘明文暂存文件）。",
    ),
    (
        "cloud_sync.scope.vault_ssh_keys",
        "SSH 私钥与公钥对（可选启用）",
    ),
    (
        "cloud_sync.scope.vault_ssh_keys_desc",
        "在端到端加密保险库中同步 ~/.ssh 密钥文件，恢复时强制应用 0600 私有权限。",
    ),
    (
        "cloud_sync.scope.vault_plugin_scopes",
        "命令片段、触发器与已注册插件同步域",
    ),
    (
        "cloud_sync.scope.vault_plugin_scopes_desc",
        "同步已注册的 SyncContributor 插件域（如 snippets、triggers），各域独立加密。",
    ),
    (
        "cloud_sync.vault.contributors_active",
        "已注册同步贡献者（{count}）",
    ),
    (
        "cloud_sync.vault.contributors_none",
        "暂未发现已注册的外部 SyncContributor 插件",
    ),
    ("cloud_sync.toggle.auto_sync", "配置修改后自动推送"),
    (
        "cloud_sync.toggle.auto_sync_desc",
        "保险库解锁状态下，修改配置后自动防抖加密并推送至远端。",
    ),
    (
        "cloud_sync.conflict.banner",
        "远端保险库已由 {device} 更新（版本 {rev}，{time}）。可打开字段级差异视图合并，或选择拉取/覆盖远端。",
    ),
    ("cloud_sync.conflict.modal.title", "字段级同步冲突合并"),
    (
        "cloud_sync.conflict.modal.subtitle",
        "{vault} · 远端版本 {rev}（来自 {device}，{time}）· {count} 项冲突（已自动合并 {auto} 项）",
    ),
    ("cloud_sync.conflict.accept_all_local", "全部保留本地"),
    ("cloud_sync.conflict.accept_all_remote", "全部采用远端"),
    ("cloud_sync.conflict.apply_merged", "应用合并方案"),
    ("cloud_sync.conflict.use_local", "使用本地"),
    ("cloud_sync.conflict.use_remote", "使用远端"),
    ("cloud_sync.conflict.local_col", "本地值"),
    ("cloud_sync.conflict.remote_col", "远端值"),
    ("cloud_sync.conflict.secret_badge", "机密"),
    ("cloud_sync.conflict.reveal", "显示"),
    ("cloud_sync.conflict.hide", "隐藏"),
    ("cloud_sync.conflict.filter_all", "全部（{count}）"),
    ("cloud_sync.conflict.cat.settings", "系统设置"),
    ("cloud_sync.conflict.cat.ssh_host", "SSH 主机"),
    ("cloud_sync.conflict.cat.ssh_tunnel", "SSH 隧道"),
    ("cloud_sync.conflict.cat.credential", "凭据"),
    ("cloud_sync.conflict.cat.ssh_key", "SSH 密钥"),
    ("cloud_sync.conflict.cat.snippet", "命令片段"),
    ("cloud_sync.conflict.cat.trigger", "输出触发器"),
    ("cloud_sync.conflict.cat.theme", "主题"),
    ("cloud_sync.conflict.cat.plugin_scope", "插件域"),
    (
        "cloud_sync.conflict.empty",
        "当前无字段级冲突——可直接应用合并结果或关闭窗口。",
    ),
    (
        "cloud_sync.conflict.summary_footer",
        "已选择：{local} 项本地 · {remote} 项远端",
    ),
    ("cloud_sync.section.history", "快照版本历史"),
    (
        "cloud_sync.history.summary",
        "本地保留 {count} 个加密历史快照（上限 {max} 个）。回滚前始终自动创建安全备份。",
    ),
    ("cloud_sync.history.modal.title", "历史快照与安全回滚"),
    (
        "cloud_sync.history.modal.subtitle",
        "保险库：{vault} · 共 {count} 个有界加密快照",
    ),
    (
        "cloud_sync.history.empty",
        "暂无历史加密快照。执行推送、拉取或点击“创建快照”后将在此展示。",
    ),
    ("cloud_sync.history.inspect", "查看详情"),
    ("cloud_sync.history.rollback", "回滚至此版本"),
    ("cloud_sync.history.confirm_rollback", "确认安全回滚"),
    (
        "cloud_sync.history.rollback_warning",
        "回滚至版本 {rev}（{time}）前，系统会自动为当前状态创建一份“回滚前安全备份”快照。",
    ),
    ("cloud_sync.history.inspected_title", "快照内容预览"),
    (
        "cloud_sync.history.item_counts",
        "配置节：{sections} · 主机：{hosts} · 隧道：{tunnels} · 凭据：{creds} · 密钥：{keys} · 插件域：{scopes}",
    ),
    ("cloud_sync.history.hash_label", "SHA-256：{hash}"),
    ("cloud_sync.history.reason.pre_push", "推送前"),
    ("cloud_sync.history.reason.post_push", "推送"),
    ("cloud_sync.history.reason.pre_pull", "拉取前"),
    ("cloud_sync.history.reason.post_pull", "拉取"),
    ("cloud_sync.history.reason.pre_merge", "合并前"),
    ("cloud_sync.history.reason.pre_rollback", "安全备份"),
    ("cloud_sync.history.reason.manual", "手动快照"),
    ("cloud_sync.section.team_vaults", "共享团队保险库"),
    (
        "cloud_sync.team.subtitle",
        "配置独立的加密团队命名空间（team/<vault_id>），支持独立 Argon2id 口令及只读/读写权限策略。",
    ),
    ("cloud_sync.team.add", "创建 / 加入团队保险库"),
    (
        "cloud_sync.team.empty",
        "尚未配置共享团队保险库。添加后可与团队安全同步共享主机、PROD/STAGING/DEV 环境标签、隧道与命令片段。",
    ),
    ("cloud_sync.team.role.read_only", "只读 (Read-Only)"),
    ("cloud_sync.team.role.read_write", "读写 (Read-Write)"),
    ("cloud_sync.team.switch_to_rw", "切换为读写"),
    ("cloud_sync.team.switch_to_ro", "切换为只读"),
    ("cloud_sync.team.unlocked", "已解锁"),
    ("cloud_sync.team.locked", "已锁定"),
    ("cloud_sync.team.unlock", "解锁"),
    ("cloud_sync.team.lock", "锁定"),
    ("cloud_sync.team.pull", "拉取"),
    ("cloud_sync.team.push", "推送"),
    ("cloud_sync.team.history", "历史"),
    ("cloud_sync.team.configure", "配置"),
    ("cloud_sync.team.remove", "移除"),
    (
        "cloud_sync.team.readonly_push_blocked",
        "只读权限策略：已禁止向远端推送",
    ),
    (
        "cloud_sync.team.readonly_items_badge",
        "{count} 项只读团队条目",
    ),
    ("cloud_sync.team.synced_items_badge", "{count} 项团队条目"),
    ("cloud_sync.team.cat.hosts", "共享主机"),
    (
        "cloud_sync.team.cat.env_tags",
        "环境标签 (PROD/STAGING/DEV)",
    ),
    ("cloud_sync.team.cat.tunnels", "SSH 隧道"),
    ("cloud_sync.team.cat.snippets", "命令片段"),
    ("cloud_sync.team.cat.credentials", "共享凭据"),
    (
        "cloud_sync.team.editor.title_new",
        "创建 / 加入共享团队保险库",
    ),
    ("cloud_sync.team.editor.title_edit", "配置共享团队保险库"),
    (
        "cloud_sync.team.editor.subtitle",
        "使用隔离的远端命名空间 team/<vault_id> 与独立的 Argon2id 密钥派生。",
    ),
    ("cloud_sync.team.field.name", "团队保险库名称"),
    ("cloud_sync.team.placeholder.name", "例如：SRE 平台运维团队"),
    (
        "cloud_sync.team.field.vault_id",
        "团队 Vault ID（命名空间标识）",
    ),
    (
        "cloud_sync.team.placeholder.vault_id",
        "例如：sre-prod（粘贴已有 ID 即可加入）",
    ),
    (
        "cloud_sync.team.field.passphrase",
        "团队共享主口令（至少 8 位）",
    ),
    (
        "cloud_sync.team.placeholder.passphrase",
        "独立团队加密口令（绝不会以明文写入 config.toml）",
    ),
    ("cloud_sync.team.field.role", "访问权限角色"),
    ("cloud_sync.team.field.categories", "团队同步类别"),
    (
        "cloud_sync.team.field.folder_override",
        "可选文件夹覆盖（同步文件夹服务商）",
    ),
    (
        "cloud_sync.team.placeholder.folder_override",
        "留空则复用个人同步目录",
    ),
    (
        "cloud_sync.team.field.gist_override",
        "可选共享 Gist ID（GitHub Gist 服务商）",
    ),
    (
        "cloud_sync.team.placeholder.gist_override",
        "留空则复用个人 Gist",
    ),
    ("cloud_sync.team.unlock_placeholder", "输入团队保险库口令…"),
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
        "Encrypt and upload Pawsh settings and opted-in vault scopes to the configured cloud sync provider",
    ),
    ("cloud_sync.pull.title", "Cloud Sync: Pull Settings Now"),
    (
        "cloud_sync.pull.desc",
        "Download, decrypt, and live-apply Pawsh settings and vault scopes from the cloud sync provider",
    ),
    ("cloud_sync.open_settings.title", "Open Cloud Sync Settings"),
    (
        "cloud_sync.open_settings.desc",
        "Configure zero-knowledge encrypted settings sync, credential vault, revision history, and team vaults",
    ),
    (
        "cloud_sync.open_history.title",
        "Cloud Sync: Revision History & Rollback",
    ),
    (
        "cloud_sync.open_history.desc",
        "Inspect bounded encrypted revision snapshots and perform one-click safe rollback",
    ),
    (
        "cloud_sync.open_conflict_diff.title",
        "Cloud Sync: Resolve Sync Conflicts",
    ),
    (
        "cloud_sync.open_conflict_diff.desc",
        "Open the interactive side-by-side field-level conflict resolution diff modal",
    ),
];

const CMD_ZH_CN: &[(&str, &str)] = &[
    ("cloud_sync.push.title", "云端同步：立即推送配置"),
    (
        "cloud_sync.push.desc",
        "将当前 Pawsh 配置及已启用的加密保险库范围加密并上传至第三方同步服务商",
    ),
    ("cloud_sync.pull.title", "云端同步：立即拉取配置"),
    (
        "cloud_sync.pull.desc",
        "从第三方同步服务商拉取、解密并即时应用 Pawsh 配置与保险库数据",
    ),
    ("cloud_sync.open_settings.title", "打开云端同步设置"),
    (
        "cloud_sync.open_settings.desc",
        "配置零知识加密云端同步、加密凭据保险库、历史版本与共享团队保险库",
    ),
    ("cloud_sync.open_history.title", "云端同步：历史快照与回滚"),
    (
        "cloud_sync.open_history.desc",
        "查看本地加密历史快照并执行带安全备份的一键回滚",
    ),
    (
        "cloud_sync.open_conflict_diff.title",
        "云端同步：解决同步冲突",
    ),
    (
        "cloud_sync.open_conflict_diff.desc",
        "打开交互式字段级本地/远端冲突对比与合并窗口",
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
        reg.set_locale(Locale::ZhCn);
        let zh_snap = reg.snapshot();
        assert_eq!(zh_snap.t("cloud_sync.tab.label"), "云端同步");
        assert_eq!(
            zh_snap.t("cloud_sync.conflict.modal.title"),
            "字段级同步冲突合并"
        );
        assert_eq!(
            zh_snap.t("cloud_sync.team.role.read_only"),
            "只读 (Read-Only)"
        );
        assert_eq!(
            zh_snap.t("cmd.cloud_sync.push.title"),
            "云端同步：立即推送配置"
        );
        assert_eq!(
            zh_snap.t("cmd.cloud_sync.open_history.title"),
            "云端同步：历史快照与回滚"
        );
    }
}
