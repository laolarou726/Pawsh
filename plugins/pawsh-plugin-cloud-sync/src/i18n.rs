//! Bilingual `en` + `zh-CN` translation bundles for `pawsh.cloud_sync`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    pub catalog CloudSyncKey (namespace = "cloud_sync") {
        TabLabel => "tab.label" {
            en: "Cloud Sync",
            zh_cn: "云端同步",
        },
        SettingsTitle => "settings.title" {
            en: "Cloud Sync",
            zh_cn: "云端同步",
        },
        StatusLocked => "status.locked" {
            en: "Vault Locked",
            zh_cn: "保险库已锁定",
        },
        StatusReady => "status.ready" {
            en: "Vault Unlocked",
            zh_cn: "保险库已解锁",
        },
        StatusTesting => "status.testing" {
            en: "Testing connection…",
            zh_cn: "正在测试连接…",
        },
        StatusPushing => "status.pushing" {
            en: "Encrypting & pushing…",
            zh_cn: "正在加密并推送…",
        },
        StatusPulling => "status.pulling" {
            en: "Pulling & decrypting…",
            zh_cn: "正在拉取并解密…",
        },
        StatusUnlocking => "status.unlocking" {
            en: "Unlocking…",
            zh_cn: "正在解锁…",
        },
        StatusLocking => "status.locking" {
            en: "Locking…",
            zh_cn: "正在锁定…",
        },
        StatusMerging => "status.merging" {
            en: "Applying merge…",
            zh_cn: "正在合并…",
        },
        StatusRollingBack => "status.rolling_back" {
            en: "Rolling back…",
            zh_cn: "正在回滚…",
        },
        StatusTeamSyncing => "status.team_syncing" {
            en: "Syncing team vault…",
            zh_cn: "正在同步团队保险库…",
        },
        StatusSynced => "status.synced" {
            en: "Synced",
            zh_cn: "已同步",
        },
        StatusConflict => "status.conflict" {
            en: "Sync Conflict",
            zh_cn: "同步冲突",
        },
        StatusError => "status.error" {
            en: "Sync Error",
            zh_cn: "同步失败",
        },
        ActionTest => "action.test" {
            en: "Test Connection",
            zh_cn: "测试连接",
        },
        ActionPush => "action.push" {
            en: "Push Now",
            zh_cn: "立即推送",
        },
        ActionPull => "action.pull" {
            en: "Pull Now",
            zh_cn: "立即拉取",
        },
        ActionUnlock => "action.unlock" {
            en: "Unlock Vault",
            zh_cn: "解锁保险库",
        },
        ActionLock => "action.lock" {
            en: "Lock Vault",
            zh_cn: "锁定保险库",
        },
        ActionSaveCreds => "action.save_creds" {
            en: "Save Credentials",
            zh_cn: "保存凭据",
        },
        ActionPullRemote => "action.pull_remote" {
            en: "Pull Remote",
            zh_cn: "拉取远端配置",
        },
        ActionForcePush => "action.force_push" {
            en: "Overwrite Remote",
            zh_cn: "覆盖远端配置",
        },
        ActionDismiss => "action.dismiss" {
            en: "Dismiss",
            zh_cn: "忽略",
        },
        ActionResolveConflicts => "action.resolve_conflicts" {
            en: "Resolve Conflicts…",
            zh_cn: "解决冲突…",
        },
        ActionOpenHistory => "action.open_history" {
            en: "Revision History…",
            zh_cn: "版本历史…",
        },
        ActionCreateCheckpoint => "action.create_checkpoint" {
            en: "Save Snapshot",
            zh_cn: "创建快照",
        },
        ActionClose => "action.close" {
            en: "Close",
            zh_cn: "关闭",
        },
        ActionCancel => "action.cancel" {
            en: "Cancel",
            zh_cn: "取消",
        },
        ActionSave => "action.save" {
            en: "Save",
            zh_cn: "保存",
        },
        SectionEncryption => "section.encryption" {
            en: "Encryption",
            zh_cn: "加密",
        },
        FieldPassphrase => "field.passphrase" {
            en: "Sync Passphrase",
            zh_cn: "同步口令",
        },
        PlaceholderPassphrase => "placeholder.passphrase" {
            en: "Master passphrase",
            zh_cn: "主口令",
        },
        FieldCipher => "field.cipher" {
            en: "Cipher",
            zh_cn: "加密算法",
        },
        CipherAes256Gcm => "cipher.aes256gcm" {
            en: "AES-256-GCM",
            zh_cn: "AES-256-GCM",
        },
        CipherChaCha20 => "cipher.chacha20" {
            en: "ChaCha20-Poly1305",
            zh_cn: "ChaCha20-Poly1305",
        },
        FieldKdfProfile => "field.kdf_profile" {
            en: "KDF Strength",
            zh_cn: "密钥派生强度",
        },
        KdfInteractive => "kdf.interactive" {
            en: "Interactive (64 MiB)",
            zh_cn: "标准（64 MiB）",
        },
        KdfSensitive => "kdf.sensitive" {
            en: "Sensitive (128 MiB)",
            zh_cn: "高强度（128 MiB）",
        },
        TooltipShowSecret => "tooltip.show_secret" {
            en: "Show secret",
            zh_cn: "显示密钥",
        },
        TooltipHideSecret => "tooltip.hide_secret" {
            en: "Hide secret",
            zh_cn: "隐藏密钥",
        },
        HintVaultPresent => "hint.vault_present" {
            en: "Saved encrypted credentials found. Enter your passphrase to unlock and restore them.",
            zh_cn: "检测到本地加密凭据，输入同步口令解锁后将自动恢复。",
        },
        HintSessionVaultSealed => "hint.session_vault_sealed" {
            en: "Vault locked. Enter your passphrase to unlock and restore session credentials.",
            zh_cn: "保险库已锁定，输入同步口令解锁后将自动恢复本次会话凭据。",
        },
        VaultUnlockedSummaryDisk => "vault.unlocked_summary_disk" {
            en: "Provider and team credentials are encrypted locally and restore automatically on unlock.",
            zh_cn: "服务商与团队凭据已加密保存至本地，下次解锁时自动恢复。",
        },
        VaultUnlockedSummaryPendingSave => "vault.unlocked_summary_pending_save" {
            en: "Provider and team credentials will be encrypted and saved automatically on sync or lock.",
            zh_cn: "服务商与团队凭据将在同步或锁定保险库时自动加密保存。",
        },
        VaultUnlockedSummarySession => "vault.unlocked_summary_session" {
            en: "Memory-only mode: credentials stay encrypted in memory across lock/unlock and clear on exit.",
            zh_cn: "仅内存模式：凭据在锁定与解锁间加密保留于内存中，退出应用后清除。",
        },
        VaultUnlockedSummaryEmpty => "vault.unlocked_summary_empty" {
            en: "Vault is unlocked and ready to encrypt and sync settings.",
            zh_cn: "保险库已解锁，可加密并同步配置。",
        },
        ToggleRememberCreds => "toggle.remember_creds" {
            en: "Save provider and team credentials",
            zh_cn: "保存服务商与团队凭据",
        },
        ToggleRememberCredsDesc => "toggle.remember_creds_desc" {
            en: "Encrypts credentials locally with your passphrase across restarts. Off keeps them in memory for this session only.",
            zh_cn: "使用同步口令在本地加密保存凭据，重启后自动恢复；关闭则仅保留在当前会话内存中。",
        },
        SecretBadgeSaved => "secret.badge.saved" {
            en: "Saved",
            zh_cn: "已保存",
        },
        SecretBadgeReady => "secret.badge.ready" {
            en: "Configured",
            zh_cn: "已填写",
        },
        SecretBadgeSession => "secret.badge.session" {
            en: "Session",
            zh_cn: "仅本次会话",
        },
        SecretBadgeLockedSaved => "secret.badge.locked_saved" {
            en: "Saved · Locked",
            zh_cn: "已保存 · 已锁定",
        },
        SecretBadgeRequired => "secret.badge.required" {
            en: "Required",
            zh_cn: "必填",
        },
        PlaceholderSecretLockedSaved => "placeholder.secret_locked_saved" {
            en: "Locked — unlock vault to restore",
            zh_cn: "已锁定 — 解锁保险库后自动恢复",
        },
        PlaceholderWebDavPassword => "placeholder.webdav_password" {
            en: "Enter password or app password",
            zh_cn: "输入密码或应用专用密码",
        },
        PlaceholderWebDavToken => "placeholder.webdav_token" {
            en: "Enter bearer token",
            zh_cn: "输入 Bearer 令牌",
        },
        PlaceholderS3SecretKey => "placeholder.s3_secret_key" {
            en: "Enter Secret Access Key",
            zh_cn: "输入 Secret Access Key",
        },
        NoticeUnlockedInMemory => "notice.unlocked_in_memory" {
            en: "Vault unlocked.",
            zh_cn: "保险库已解锁。",
        },
        NoticeUnlockedRestoredDisk => "notice.unlocked_restored_disk" {
            en: "Vault unlocked and saved credentials restored.",
            zh_cn: "保险库已解锁，已自动恢复本地保存的凭据。",
        },
        NoticeUnlockedRestoredSession => "notice.unlocked_restored_session" {
            en: "Vault unlocked and session credentials restored.",
            zh_cn: "保险库已解锁，已自动恢复本次会话凭据。",
        },
        NoticeCredsSaved => "notice.creds_saved" {
            en: "Encrypted credentials saved locally.",
            zh_cn: "加密凭据已保存至本地。",
        },
        NoticeCredsMemoryOnly => "notice.creds_memory_only" {
            en: "Local credential file removed; credentials kept in memory for this session.",
            zh_cn: "已删除本地加密凭据文件，凭据仅保留在当前会话内存中。",
        },
        NoticeNoRemoteVault => "notice.no_remote_vault" {
            en: "No remote encrypted vault found yet — click Push Now to initialize it.",
            zh_cn: "远端尚未找到加密同步数据，请先点击“立即推送”初始化。",
        },
        NoticePushed => "notice.pushed" (fn notice_pushed(rev)) {
            en: "Pushed encrypted vault (rev {rev}).",
            zh_cn: "已加密推送至云端（版本 {rev}）。",
        },
        NoticePulled => "notice.pulled" (fn notice_pulled(device, rev)) {
            en: "Pulled and applied encrypted vault from {device} (rev {rev}).",
            zh_cn: "已从 {device} 拉取并应用加密配置（版本 {rev}）。",
        },
        NoticeConflictMerged => "notice.conflict_merged" {
            en: "Merged conflict resolution applied locally — click Push Now to publish.",
            zh_cn: "已在本地应用冲突合并结果，点击“立即推送”即可发布到云端。",
        },
        NoticeCheckpointSaved => "notice.checkpoint_saved" {
            en: "Saved encrypted checkpoint snapshot.",
            zh_cn: "已保存加密手动快照。",
        },
        NoticeRolledBack => "notice.rolled_back" (fn notice_rolled_back(rev)) {
            en: "Rolled back to rev {rev} (safety backup saved automatically).",
            zh_cn: "已回滚至版本 {rev}（已自动创建回滚前安全备份）。",
        },
        ErrWeakPassphrase => "err.weak_passphrase" {
            en: "Sync passphrase must be at least 8 characters.",
            zh_cn: "同步口令长度至少需要 8 个字符。",
        },
        ErrWrongPassphrase => "err.wrong_passphrase" {
            en: "Failed to unlock vault: incorrect passphrase or corrupted credentials.",
            zh_cn: "解锁失败：同步口令不正确或本地加密凭据已损坏。",
        },
        ErrUnlockRequiredForSync => "err.unlock_required_for_sync" {
            en: "Vault is locked. Enter your sync passphrase and click Unlock Vault before syncing.",
            zh_cn: "保险库已锁定，请先输入同步口令并点击“解锁保险库”后再执行同步。",
        },
        ErrUnlockRequiredForTest => "err.unlock_required_for_test" {
            en: "Vault is locked. Unlock the vault first to restore your saved provider credentials before testing connection.",
            zh_cn: "保险库已锁定，请先解锁保险库以恢复已保存的服务商凭据后再测试连接。",
        },
        ErrUnlockRequiredForSave => "err.unlock_required_for_save" {
            en: "Unlock the vault with your sync passphrase before saving credentials.",
            zh_cn: "请先使用同步口令解锁保险库，再保存加密凭据。",
        },
        ErrUnlockRequiredForAction => "err.unlock_required_for_action" {
            en: "Unlock the vault with your sync passphrase first.",
            zh_cn: "请先使用同步口令解锁保险库。",
        },
        ErrMissingS3Credentials => "err.missing_s3_credentials" {
            en: "S3 Access Key ID and Secret Access Key are required.",
            zh_cn: "请填写 S3 Access Key ID 和 Secret Access Key。",
        },
        ErrMissingS3AccessKey => "err.missing_s3_access_key" {
            en: "S3 Access Key ID is required.",
            zh_cn: "请填写 S3 Access Key ID。",
        },
        ErrMissingS3SecretKey => "err.missing_s3_secret_key" {
            en: "S3 Secret Access Key is required.",
            zh_cn: "请填写 S3 Secret Access Key。",
        },
        ErrMissingGithubPat => "err.missing_github_pat" {
            en: "GitHub Personal Access Token (gist scope) is required.",
            zh_cn: "请填写具备 gist 权限的 GitHub 个人访问令牌。",
        },
        ErrMissingEndpointUrl => "err.missing_endpoint_url" {
            en: "Storage endpoint URL must not be empty.",
            zh_cn: "存储服务端点 URL 不能为空。",
        },
        ErrInvalidS3Bucket => "err.invalid_s3_bucket" {
            en: "Enter a valid S3 bucket name.",
            zh_cn: "请填写有效的 S3 存储桶名称。",
        },
        ErrMissingFolderPath => "err.missing_folder_path" {
            en: "Sync folder path must not be empty.",
            zh_cn: "同步文件夹路径不能为空。",
        },
        ErrHttpsRequired => "err.https_required" {
            en: "HTTPS is required (enable 'Allow insecure HTTP' only for trusted LAN servers).",
            zh_cn: "需要 HTTPS 连接（仅在受信任的局域网服务中启用“允许不安全的 HTTP”）。",
        },
        SectionProvider => "section.provider" {
            en: "Storage Provider",
            zh_cn: "存储服务商",
        },
        ProviderGithubGist => "provider.github_gist" {
            en: "GitHub Gist",
            zh_cn: "GitHub Gist",
        },
        ProviderWebDav => "provider.webdav" {
            en: "WebDAV",
            zh_cn: "WebDAV",
        },
        ProviderS3 => "provider.s3" {
            en: "S3 Compatible",
            zh_cn: "S3 兼容存储",
        },
        ProviderFolder => "provider.folder" {
            en: "Sync Folder",
            zh_cn: "同步文件夹",
        },
        FieldGithubPat => "field.github_pat" {
            en: "Personal Access Token",
            zh_cn: "个人访问令牌",
        },
        PlaceholderGithubPat => "placeholder.github_pat" {
            en: "ghp_… or github_pat_…",
            zh_cn: "ghp_… 或 github_pat_…",
        },
        FieldGistId => "field.gist_id" {
            en: "Gist ID",
            zh_cn: "Gist ID",
        },
        PlaceholderGistId => "placeholder.gist_id" {
            en: "Leave empty to auto-create",
            zh_cn: "留空自动创建私有 Gist",
        },
        FieldGistFilename => "field.gist_filename" {
            en: "Vault Filename",
            zh_cn: "同步文件名",
        },
        FieldWebDavUrl => "field.webdav_url" {
            en: "WebDAV Endpoint URL",
            zh_cn: "WebDAV 服务地址",
        },
        PlaceholderWebDavUrl => "placeholder.webdav_url" {
            en: "https://dav.example.com/remote.php/dav/files/user/Pawsh",
            zh_cn: "https://dav.jianguoyun.com/dav/Pawsh",
        },
        FieldWebDavPath => "field.webdav_path" {
            en: "Remote File Path",
            zh_cn: "远端文件路径",
        },
        FieldWebDavAuth => "field.webdav_auth" {
            en: "Authentication Mode",
            zh_cn: "认证方式",
        },
        AuthBasic => "auth.basic" {
            en: "Basic Auth",
            zh_cn: "Basic 认证",
        },
        AuthBearer => "auth.bearer" {
            en: "Bearer Token",
            zh_cn: "Bearer 令牌",
        },
        FieldWebDavUsername => "field.webdav_username" {
            en: "Username",
            zh_cn: "用户名",
        },
        FieldWebDavPassword => "field.webdav_password" {
            en: "Password / App Password",
            zh_cn: "密码 / 应用专用密码",
        },
        FieldWebDavToken => "field.webdav_token" {
            en: "Bearer Token",
            zh_cn: "Bearer 令牌",
        },
        ToggleAllowHttp => "toggle.allow_http" {
            en: "Allow insecure HTTP",
            zh_cn: "允许不安全的 HTTP",
        },
        FieldS3Endpoint => "field.s3_endpoint" {
            en: "S3 Endpoint URL",
            zh_cn: "S3 端点 URL",
        },
        PlaceholderS3Endpoint => "placeholder.s3_endpoint" {
            en: "https://<account>.r2.cloudflarestorage.com",
            zh_cn: "https://<account>.r2.cloudflarestorage.com",
        },
        FieldS3Region => "field.s3_region" {
            en: "Region",
            zh_cn: "区域",
        },
        FieldS3Bucket => "field.s3_bucket" {
            en: "Bucket Name",
            zh_cn: "存储桶",
        },
        FieldS3ObjectKey => "field.s3_object_key" {
            en: "Object Key",
            zh_cn: "对象路径",
        },
        FieldS3AccessKey => "field.s3_access_key" {
            en: "Access Key ID",
            zh_cn: "Access Key ID",
        },
        FieldS3SecretKey => "field.s3_secret_key" {
            en: "Secret Access Key",
            zh_cn: "Secret Access Key",
        },
        ToggleS3PathStyle => "toggle.s3_path_style" {
            en: "Force path-style URLs",
            zh_cn: "强制使用 Path-Style URL",
        },
        ToggleS3PathStyleDesc => "toggle.s3_path_style_desc" {
            en: "For R2, MinIO, B2, and custom endpoints",
            zh_cn: "适用于 R2、MinIO、B2 及自定义端点",
        },
        FieldFolderPath => "field.folder_path" {
            en: "Sync Folder Path",
            zh_cn: "同步文件夹路径",
        },
        PlaceholderFolderPath => "placeholder.folder_path" {
            en: "OneDrive, iCloud Drive, Dropbox, or Syncthing folder",
            zh_cn: "OneDrive、iCloud Drive、Dropbox 或 Syncthing 目录",
        },
        FieldFolderFilename => "field.folder_filename" {
            en: "Encrypted File Name",
            zh_cn: "加密文件名",
        },
        SectionScopes => "section.scopes" {
            en: "Sync Scopes & Automation",
            zh_cn: "同步范围与自动化",
        },
        ScopeCore => "scope.core" {
            en: "Core & Terminal Settings",
            zh_cn: "核心与终端设置",
        },
        ScopeCoreDesc => "scope.core_desc" {
            en: "Fonts, cursor, scrollback, copy/paste, locale, and window preferences.",
            zh_cn: "字体、光标、滚屏历史、复制粘贴、界面语言与窗口偏好。",
        },
        ScopeAppearance => "scope.appearance" {
            en: "Appearance & Custom Themes",
            zh_cn: "外观与自定义主题",
        },
        ScopeAppearanceDesc => "scope.appearance_desc" {
            en: "Theme, acrylic effects, motion, minimap, status bar, and custom themes.",
            zh_cn: "主题、亚克力背景、动效、小地图、状态栏与自定义主题。",
        },
        ScopePlugins => "scope.plugins" {
            en: "Plugins & Workspace Settings",
            zh_cn: "插件与工作区设置",
        },
        ScopePluginsDesc => "scope.plugins_desc" {
            en: "Enabled plugins, tab groups, highlighter rules, and notifications.",
            zh_cn: "插件启用状态、标签分组、高亮规则与通知设置。",
        },
        ScopeHosts => "scope.hosts" {
            en: "SSH Host List (Encrypted Metadata)",
            zh_cn: "SSH 主机列表（加密元数据）",
        },
        ScopeHostsDesc => "scope.hosts_desc" {
            en: "Non-secret SSH host profiles, nested folders, and TOTP/SSH-config metadata (never passwords, keys, or TOTP secrets).",
            zh_cn: "仅同步非机密 SSH 主机配置、嵌套文件夹与 TOTP/SSH 配置元数据（绝不导出密码、私钥或 TOTP 密钥）。",
        },
        ScopeKeybindings => "scope.keybindings" {
            en: "Custom Keybindings (Encrypted)",
            zh_cn: "自定义快捷键（加密）",
        },
        ScopeKeybindingsDesc => "scope.keybindings_desc" {
            en: "User keybinding overrides with atomic persistence and immediate live resync.",
            zh_cn: "同步用户自定义快捷键覆盖，拉取后原子写入并立即实时生效。",
        },
        ScopeLaunchConfigs => "scope.launch_configs" {
            en: "Named Launch Configs (Encrypted)",
            zh_cn: "命名启动配置（加密）",
        },
        ScopeLaunchConfigsDesc => "scope.launch_configs_desc" {
            en: "User launch configs with mandatory secret redaction (excludes repo workspaces and workspace trust).",
            zh_cn: "同步用户命名启动配置并强制脱敏环境变量密钥（严格排除仓库工作区与信任记录）。",
        },
        ScopeRunbooks => "scope.runbooks" {
            en: "Markdown Runbooks (Encrypted)",
            zh_cn: "Markdown 操作手册（加密）",
        },
        ScopeRunbooksDesc => "scope.runbooks_desc" {
            en: "Syncs your Markdown runbooks library end-to-end encrypted with idempotent merge.",
            zh_cn: "端到端加密同步 Markdown 操作手册库并支持幂等合并。",
        },
        ScopeHistory => "scope.history" {
            en: "Command History (Encrypted)",
            zh_cn: "命令历史（加密）",
        },
        ScopeHistoryDesc => "scope.history_desc" {
            en: "Opt-in end-to-end encrypted command history sync with automatic deduplication and secret redaction.",
            zh_cn: "可选的端到端加密命令历史同步，自动去重并在同步前脱敏敏感信息。",
        },
        ScopeStatusSynced => "scope.status.synced" (fn scope_status_synced(count)) {
            en: "Synced · {count}",
            zh_cn: "已同步 · {count}",
        },
        ScopeStatusSkipped => "scope.status.skipped" {
            en: "Unavailable",
            zh_cn: "未启用服务",
        },
        ScopeStatusError => "scope.status.error" {
            en: "Sync Error",
            zh_cn: "同步异常",
        },
        ScopeShortHosts => "scope.short.hosts" {
            en: "Hosts",
            zh_cn: "主机列表",
        },
        ScopeShortKeybindings => "scope.short.keybindings" {
            en: "Keybindings",
            zh_cn: "快捷键",
        },
        ScopeShortLaunchConfigs => "scope.short.launch_configs" {
            en: "Launch Configs",
            zh_cn: "启动配置",
        },
        ScopeShortRunbooks => "scope.short.runbooks" {
            en: "Runbooks",
            zh_cn: "操作手册",
        },
        ScopeShortHistory => "scope.short.history" {
            en: "History",
            zh_cn: "命令历史",
        },
        SectionVault => "section.vault" {
            en: "Credential & Snippet Vault",
            zh_cn: "凭据与片段保险库",
        },
        ScopeEncryptedVault => "scope.encrypted_vault" {
            en: "Enable vault sync",
            zh_cn: "启用保险库同步",
        },
        ScopeVaultSshCreds => "scope.vault_ssh_creds" {
            en: "SSH Credentials & Key Passphrases",
            zh_cn: "SSH 凭据与密钥口令",
        },
        ScopeVaultSshKeys => "scope.vault_ssh_keys" {
            en: "SSH Private & Public Keys",
            zh_cn: "SSH 私钥与公钥",
        },
        ScopeVaultPluginScopes => "scope.vault_plugin_scopes" {
            en: "Snippets, Triggers & Registered Plugin Scopes",
            zh_cn: "命令片段、触发器与已注册插件同步域",
        },
        VaultContributorsActive => "vault.contributors_active" (fn vault_contributors_active(count)) {
            en: "Active Sync Contributors ({count})",
            zh_cn: "已注册同步贡献者（{count}）",
        },
        VaultContributorsNone => "vault.contributors_none" {
            en: "No plugin contributors registered",
            zh_cn: "暂无已注册的插件贡献者",
        },
        ToggleAutoSync => "toggle.auto_sync" {
            en: "Auto-sync on settings change (Opt-In)",
            zh_cn: "配置变更后自动防抖同步（可选）",
        },
        ToggleAutoSyncDesc => "toggle.auto_sync_desc" {
            en: "Coalesces rapid edits into a single encrypted push after the debounce interval (zero idle wakeups when off).",
            zh_cn: "在防抖间隔内合并连续修改为一次加密推送；关闭时零后台唤醒。",
        },
        FieldAutoSyncInterval => "field.auto_sync_interval" {
            en: "Debounce Interval",
            zh_cn: "防抖间隔",
        },
        AutoSyncIntervalSecs => "auto_sync.interval_secs" (fn auto_sync_interval_secs(secs)) {
            en: "{secs}s",
            zh_cn: "{secs} 秒",
        },
        AutoSyncIntervalMins => "auto_sync.interval_mins" (fn auto_sync_interval_mins(mins)) {
            en: "{mins}m",
            zh_cn: "{mins} 分钟",
        },
        ConflictBanner => "conflict.banner" (fn conflict_banner(device, rev, time)) {
            en: "Remote changed on {device} (rev {rev}, {time}).",
            zh_cn: "远端已由 {device} 更新（版本 {rev}，{time}）。",
        },
        ConflictModalTitle => "conflict.modal.title" {
            en: "Resolve Sync Conflicts",
            zh_cn: "解决同步冲突",
        },
        ConflictModalSubtitle => "conflict.modal.subtitle" (fn conflict_modal_subtitle(vault, rev, device, time, count, auto)) {
            en: "{vault} · Remote rev {rev} from {device} ({time}) · {count, plural, one {# conflict} other {# conflicts}} ({auto} auto-merged)",
            zh_cn: "{vault} · 远端版本 {rev}（来自 {device}，{time}）· {count} 项冲突（已自动合并 {auto} 项）",
        },
        ConflictAcceptAllLocal => "conflict.accept_all_local" {
            en: "Accept All Local",
            zh_cn: "全部保留本地",
        },
        ConflictAcceptAllRemote => "conflict.accept_all_remote" {
            en: "Accept All Remote",
            zh_cn: "全部采用远端",
        },
        ConflictApplyMerged => "conflict.apply_merged" {
            en: "Apply Merge",
            zh_cn: "应用合并",
        },
        ConflictUseLocal => "conflict.use_local" {
            en: "Use Local",
            zh_cn: "使用本地",
        },
        ConflictUseRemote => "conflict.use_remote" {
            en: "Use Remote",
            zh_cn: "使用远端",
        },
        ConflictLocalCol => "conflict.local_col" {
            en: "Local Value",
            zh_cn: "本地值",
        },
        ConflictRemoteCol => "conflict.remote_col" {
            en: "Remote Value",
            zh_cn: "远端值",
        },
        ConflictSecretBadge => "conflict.secret_badge" {
            en: "SECRET",
            zh_cn: "机密",
        },
        ConflictReveal => "conflict.reveal" {
            en: "Reveal",
            zh_cn: "显示",
        },
        ConflictHide => "conflict.hide" {
            en: "Hide",
            zh_cn: "隐藏",
        },
        ConflictFilterAll => "conflict.filter_all" (fn conflict_filter_all(count)) {
            en: "All ({count})",
            zh_cn: "全部（{count}）",
        },
        ConflictCatSettings => "conflict.cat.settings" {
            en: "Settings",
            zh_cn: "系统设置",
        },
        ConflictCatSshHost => "conflict.cat.ssh_host" {
            en: "SSH Host",
            zh_cn: "SSH 主机",
        },
        ConflictCatSshTunnel => "conflict.cat.ssh_tunnel" {
            en: "SSH Tunnel",
            zh_cn: "SSH 隧道",
        },
        ConflictCatCredential => "conflict.cat.credential" {
            en: "Credential",
            zh_cn: "凭据",
        },
        ConflictCatSshKey => "conflict.cat.ssh_key" {
            en: "SSH Key",
            zh_cn: "SSH 密钥",
        },
        ConflictCatSnippet => "conflict.cat.snippet" {
            en: "Snippet",
            zh_cn: "命令片段",
        },
        ConflictCatTrigger => "conflict.cat.trigger" {
            en: "Trigger",
            zh_cn: "输出触发器",
        },
        ConflictCatTheme => "conflict.cat.theme" {
            en: "Theme",
            zh_cn: "主题",
        },
        ConflictCatPluginScope => "conflict.cat.plugin_scope" {
            en: "Plugin Scope",
            zh_cn: "插件域",
        },
        ConflictEmpty => "conflict.empty" {
            en: "No conflicts.",
            zh_cn: "无冲突。",
        },
        ConflictSummaryFooter => "conflict.summary_footer" (fn conflict_summary_footer(local, remote)) {
            en: "Selected: {local} Local · {remote} Remote",
            zh_cn: "已选择：{local} 项本地 · {remote} 项远端",
        },
        SectionHistory => "section.history" {
            en: "Snapshot Revision History",
            zh_cn: "快照版本历史",
        },
        HistorySummary => "history.summary" (fn history_summary(count, max)) {
            en: "{count, plural, one {# snapshot} other {# snapshots}} stored (max {max}).",
            zh_cn: "本地保留 {count} 个快照（上限 {max} 个）。",
        },
        HistoryModalTitle => "history.modal.title" {
            en: "Revision History",
            zh_cn: "历史快照",
        },
        HistoryModalSubtitle => "history.modal.subtitle" (fn history_modal_subtitle(vault, count)) {
            en: "{vault} · {count, plural, one {# snapshot} other {# snapshots}}",
            zh_cn: "{vault} · {count} 个快照",
        },
        HistoryEmpty => "history.empty" {
            en: "No snapshots yet.",
            zh_cn: "暂无快照。",
        },
        HistoryInspect => "history.inspect" {
            en: "Inspect",
            zh_cn: "查看详情",
        },
        HistoryRollback => "history.rollback" {
            en: "Rollback",
            zh_cn: "回滚至此版本",
        },
        HistoryConfirmRollback => "history.confirm_rollback" {
            en: "Confirm Rollback",
            zh_cn: "确认回滚",
        },
        HistoryRollbackWarning => "history.rollback_warning" (fn history_rollback_warning(rev, time)) {
            en: "Creates a backup before rolling back to rev {rev} ({time}).",
            zh_cn: "回滚至版本 {rev}（{time}）前会自动创建备份。",
        },
        HistoryInspectedTitle => "history.inspected_title" {
            en: "Snapshot Preview",
            zh_cn: "快照预览",
        },
        HistoryInspectedCreds => "history.inspected_creds" (fn history_inspected_creds(items)) {
            en: "Credentials: {items}",
            zh_cn: "凭据：{items}",
        },
        HistoryInspectedScopes => "history.inspected_scopes" (fn history_inspected_scopes(items)) {
            en: "Scopes: {items}",
            zh_cn: "同步域：{items}",
        },
        HistoryItemCounts => "history.item_counts" (fn history_item_counts(sections, hosts, tunnels, creds, keys, scopes)) {
            en: "Sections: {sections} · Hosts: {hosts} · Tunnels: {tunnels} · Creds: {creds} · Keys: {keys} · Scopes: {scopes}",
            zh_cn: "配置节：{sections} · 主机：{hosts} · 隧道：{tunnels} · 凭据：{creds} · 密钥：{keys} · 插件域：{scopes}",
        },
        HistoryHashLabel => "history.hash_label" (fn history_hash_label(hash)) {
            en: "SHA-256: {hash}",
            zh_cn: "SHA-256：{hash}",
        },
        HistoryReasonPrePush => "history.reason.pre_push" {
            en: "Pre-Push",
            zh_cn: "推送前",
        },
        HistoryReasonPostPush => "history.reason.post_push" {
            en: "Push",
            zh_cn: "推送",
        },
        HistoryReasonPrePull => "history.reason.pre_pull" {
            en: "Pre-Pull",
            zh_cn: "拉取前",
        },
        HistoryReasonPostPull => "history.reason.post_pull" {
            en: "Pull",
            zh_cn: "拉取",
        },
        HistoryReasonPreMerge => "history.reason.pre_merge" {
            en: "Pre-Merge",
            zh_cn: "合并前",
        },
        HistoryReasonPreRollback => "history.reason.pre_rollback" {
            en: "Safety Backup",
            zh_cn: "安全备份",
        },
        HistoryReasonManual => "history.reason.manual" {
            en: "Checkpoint",
            zh_cn: "手动快照",
        },
        SectionTeamVaults => "section.team_vaults" {
            en: "Shared Team Vaults",
            zh_cn: "共享团队保险库",
        },
        TeamAdd => "team.add" {
            en: "Add Team Vault",
            zh_cn: "添加团队保险库",
        },
        TeamEmpty => "team.empty" {
            en: "No team vaults configured.",
            zh_cn: "尚未配置团队保险库。",
        },
        TeamRoleReadOnly => "team.role.read_only" {
            en: "Read-Only",
            zh_cn: "只读",
        },
        TeamRoleReadWrite => "team.role.read_write" {
            en: "Read-Write",
            zh_cn: "读写",
        },
        TeamSwitchToRw => "team.switch_to_rw" {
            en: "Switch to Read-Write",
            zh_cn: "切换为读写",
        },
        TeamSwitchToRo => "team.switch_to_ro" {
            en: "Switch to Read-Only",
            zh_cn: "切换为只读",
        },
        TeamUnlocked => "team.unlocked" {
            en: "Unlocked",
            zh_cn: "已解锁",
        },
        TeamLocked => "team.locked" {
            en: "Locked",
            zh_cn: "已锁定",
        },
        TeamUnlock => "team.unlock" {
            en: "Unlock",
            zh_cn: "解锁",
        },
        TeamLock => "team.lock" {
            en: "Lock",
            zh_cn: "锁定",
        },
        TeamPull => "team.pull" {
            en: "Pull",
            zh_cn: "拉取",
        },
        TeamPush => "team.push" {
            en: "Push",
            zh_cn: "推送",
        },
        TeamHistory => "team.history" {
            en: "History",
            zh_cn: "历史",
        },
        TeamConfigure => "team.configure" {
            en: "Configure",
            zh_cn: "配置",
        },
        TeamRemove => "team.remove" {
            en: "Remove",
            zh_cn: "移除",
        },
        TeamReadonlyPushBlocked => "team.readonly_push_blocked" {
            en: "Read-Only role: pushes blocked by policy",
            zh_cn: "只读权限策略：已禁止向远端推送",
        },
        TeamReadonlyItemsBadge => "team.readonly_items_badge" (fn team_readonly_items_badge(count)) {
            en: "{count, plural, one {# Read-Only Team Item} other {# Read-Only Team Items}}",
            zh_cn: "{count} 项只读团队条目",
        },
        TeamSyncedItemsBadge => "team.synced_items_badge" (fn team_synced_items_badge(count)) {
            en: "{count, plural, one {# Team Item} other {# Team Items}}",
            zh_cn: "{count} 项团队条目",
        },
        TeamCatHosts => "team.cat.hosts" {
            en: "Shared Hosts",
            zh_cn: "共享主机",
        },
        TeamCatEnvTags => "team.cat.env_tags" {
            en: "Env Tags (PROD/STAGING/DEV)",
            zh_cn: "环境标签 (PROD/STAGING/DEV)",
        },
        TeamCatTunnels => "team.cat.tunnels" {
            en: "SSH Tunnels",
            zh_cn: "SSH 隧道",
        },
        TeamCatSnippets => "team.cat.snippets" {
            en: "Snippets",
            zh_cn: "命令片段",
        },
        TeamCatCredentials => "team.cat.credentials" {
            en: "Shared Credentials",
            zh_cn: "共享凭据",
        },
        TeamEditorTitleNew => "team.editor.title_new" {
            en: "Create / Join Team Vault",
            zh_cn: "创建 / 加入共享团队保险库",
        },
        TeamEditorTitleEdit => "team.editor.title_edit" {
            en: "Configure Team Vault",
            zh_cn: "配置共享团队保险库",
        },
        TeamFieldName => "team.field.name" {
            en: "Team Vault Name",
            zh_cn: "团队保险库名称",
        },
        TeamPlaceholderName => "team.placeholder.name" {
            en: "e.g. SRE Platform Team",
            zh_cn: "例如：SRE 平台运维团队",
        },
        TeamFieldVaultId => "team.field.vault_id" {
            en: "Team Vault ID",
            zh_cn: "团队 Vault ID",
        },
        TeamPlaceholderVaultId => "team.placeholder.vault_id" {
            en: "e.g. sre-prod",
            zh_cn: "例如：sre-prod",
        },
        TeamFieldPassphrase => "team.field.passphrase" {
            en: "Shared Passphrase",
            zh_cn: "共享口令",
        },
        TeamPlaceholderPassphrase => "team.placeholder.passphrase" {
            en: "Team passphrase",
            zh_cn: "团队口令",
        },
        TeamFieldRole => "team.field.role" {
            en: "Role",
            zh_cn: "权限角色",
        },
        TeamFieldCategories => "team.field.categories" {
            en: "Synced Team Categories",
            zh_cn: "团队同步类别",
        },
        TeamFieldFolderOverride => "team.field.folder_override" {
            en: "Folder Override",
            zh_cn: "文件夹覆盖",
        },
        TeamPlaceholderFolderOverride => "team.placeholder.folder_override" {
            en: "Leave empty to inherit personal folder",
            zh_cn: "留空则复用个人同步目录",
        },
        TeamFieldGistOverride => "team.field.gist_override" {
            en: "Shared Gist ID",
            zh_cn: "共享 Gist ID",
        },
        TeamPlaceholderGistOverride => "team.placeholder.gist_override" {
            en: "Leave empty to inherit personal gist",
            zh_cn: "留空则复用个人 Gist",
        },
        TeamUnlockPlaceholder => "team.unlock_placeholder" {
            en: "Enter team passphrase…",
            zh_cn: "输入团队保险库口令…",
        },
        TeamRoleOwner => "team.role.owner" {
            en: "Owner",
            zh_cn: "所有者",
        },
        TeamRoleAdmin => "team.role.admin" {
            en: "Admin",
            zh_cn: "管理员",
        },
        TeamRoleEditor => "team.role.editor" {
            en: "Editor",
            zh_cn: "编辑者",
        },
        TeamRoleViewer => "team.role.viewer" {
            en: "Viewer",
            zh_cn: "只读成员",
        },
        TeamSignedBadge => "team.signed_badge" {
            en: "Ed25519 Verified",
            zh_cn: "Ed25519 已签名校验",
        },
        TeamEncRotationBadge => "team.enc_rotation_badge" {
            en: "Rotate Vault Key",
            zh_cn: "建议轮换加密口令",
        },
        TeamSecurityAuditBtn => "team.security_audit_btn" {
            en: "Security & Audit…",
            zh_cn: "安全与审计…",
        },
        TeamSecurityTitle => "team.security.title" {
            en: "Team Vault Security & Audit Trail",
            zh_cn: "团队保险库安全与审计日志",
        },
        TeamSecuritySubtitle => "team.security.subtitle" (fn team_security_subtitle(name, epoch)) {
            en: "{name} · Verified Manifest Epoch #{epoch}",
            zh_cn: "{name} · 已校验成员清单纪元 #{epoch}",
        },
        TeamRotationWarningBanner => "team.security.rotation_warning" {
            en: "A member key was revoked. Rotate the shared team vault passphrase and re-push so revoked members cannot decrypt future snapshots.",
            zh_cn: "检测到成员密钥已被吊销。请尽快轮换团队保险库共享口令并重新推送，防止已吊销成员解密后续快照。",
        },
        TeamRotationAckBtn => "team.security.rotation_ack" {
            en: "Mark Rotated",
            zh_cn: "标记已轮换",
        },
        TeamSigningSection => "team.security.signing_section" {
            en: "Ed25519 Signing Identity (OS Keychain Only)",
            zh_cn: "Ed25519 签名身份（仅存于系统钥匙串）",
        },
        TeamSigningKeyActive => "team.security.key_active" (fn team_signing_key_active(key_id)) {
            en: "Active key in OS keychain: {key_id}",
            zh_cn: "系统钥匙串中的活动密钥：{key_id}",
        },
        TeamSigningKeyMissing => "team.security.key_missing" {
            en: "No local Ed25519 signing key initialized yet.",
            zh_cn: "尚未在系统钥匙串中初始化本地 Ed25519 签名密钥。",
        },
        TeamSigningKeyInitBtn => "team.security.key_init" {
            en: "Initialize Ed25519 Key",
            zh_cn: "初始化 Ed25519 密钥",
        },
        TeamSigningKeyRotateBtn => "team.security.key_rotate" {
            en: "Rotate My Signing Key",
            zh_cn: "轮换我的签名密钥",
        },
        TeamSigningKeyRotateRevokeBtn => "team.security.key_rotate_revoke" {
            en: "Rotate & Revoke Old Key",
            zh_cn: "轮换并立即吊销旧密钥",
        },
        TeamMembersSection => "team.security.members_section" {
            en: "Signed Member Manifest",
            zh_cn: "已签名成员清单",
        },
        TeamRevokedKeysSection => "team.security.revoked_section" {
            en: "Revoked Signing Keys",
            zh_cn: "已吊销签名密钥",
        },
        TeamRevokeKeyBtn => "team.security.revoke_key" {
            en: "Revoke Key",
            zh_cn: "吊销密钥",
        },
        TeamAuditSection => "team.security.audit_section" {
            en: "Tamper-Evident Audit Trail",
            zh_cn: "防篡改审计日志",
        },
        TeamAuditChainVerified => "team.security.audit_verified" (fn team_audit_chain_verified(count)) {
            en: "Hash Chain Verified ({count})",
            zh_cn: "哈希链校验通过（{count}）",
        },
        TeamAuditChainTampered => "team.security.audit_tampered" (fn team_audit_chain_tampered(count)) {
            en: "Tampering Detected ({count})",
            zh_cn: "检测到篡改（{count}）",
        },
        TeamAuditSearchPlaceholder => "team.security.audit_search_placeholder" {
            en: "Filter audit trail by member, key ID, or detail…",
            zh_cn: "按成员、密钥 ID 或详情搜索审计日志…",
        },
        TeamAuditFilterAll => "team.security.audit_filter_all" {
            en: "All",
            zh_cn: "全部",
        },
        TeamAuditFilterPush => "team.security.audit_filter_push" {
            en: "Pushes",
            zh_cn: "推送",
        },
        TeamAuditFilterManifest => "team.security.audit_filter_manifest" {
            en: "Manifest",
            zh_cn: "清单",
        },
        TeamAuditFilterKeys => "team.security.audit_filter_keys" {
            en: "Key Ops",
            zh_cn: "密钥变更",
        },
        TeamAuditFilterRejected => "team.security.audit_filter_rejected" {
            en: "Rejected",
            zh_cn: "已拒绝",
        },
        TeamAuditBadgeVerified => "team.security.badge_verified" {
            en: "Verified",
            zh_cn: "已验证",
        },
        TeamAuditBadgeHistorical => "team.security.badge_historical" {
            en: "Historical Key",
            zh_cn: "历史密钥",
        },
        TeamAuditBadgeUnsigned => "team.security.badge_unsigned" {
            en: "Hash-Chained",
            zh_cn: "链式记录",
        },
        TeamAuditBadgeTampered => "team.security.badge_tampered" {
            en: "Tampered",
            zh_cn: "已篡改",
        },
        TeamAuditEmpty => "team.security.audit_empty" {
            en: "No matching audit events recorded yet.",
            zh_cn: "暂无匹配的审计事件记录。",
        },
        TeamAuditActionPush => "team.security.action.push" {
            en: "Signed Push",
            zh_cn: "签名推送",
        },
        TeamAuditActionManifest => "team.security.action.manifest" {
            en: "Manifest Updated",
            zh_cn: "成员清单变更",
        },
        TeamAuditActionMemberAdded => "team.security.action.member_added" {
            en: "Member Added",
            zh_cn: "新增成员",
        },
        TeamAuditActionRoleChanged => "team.security.action.role_changed" {
            en: "Role Changed",
            zh_cn: "角色变更",
        },
        TeamAuditActionKeyRotated => "team.security.action.key_rotated" {
            en: "Key Rotated",
            zh_cn: "密钥轮换",
        },
        TeamAuditActionKeyRevoked => "team.security.action.key_revoked" {
            en: "Key Revoked",
            zh_cn: "密钥吊销",
        },
        TeamAuditActionRejected => "team.security.action.rejected" {
            en: "Verification Rejected",
            zh_cn: "校验拦截",
        },
        TeamRevokeReasonUi => "team.security.revoke_reason.ui" {
            en: "Revoked via Team Security",
            zh_cn: "通过团队安全面板吊销",
        },
        TeamRevokeReasonSelfRotation => "team.security.revoke_reason.self_rotation" {
            en: "Self key rotation",
            zh_cn: "自助密钥轮换",
        },
        TeamRevokeReasonAdmin => "team.security.revoke_reason.admin" {
            en: "Revoked by Admin",
            zh_cn: "由管理员吊销",
        },
        TeamViewerSwitchBlocked => "team.security.viewer_switch_blocked" {
            en: "Verified Viewer role is read-only and cannot switch to Read-Write.",
            zh_cn: "已校验的只读成员无法切换为读写权限。",
        },
        MetaLastSync => "meta.last_sync" (fn meta_last_sync(time, rev)) {
            en: "Last sync: {time} (rev {rev})",
            zh_cn: "上次同步：{time}（版本 {rev}）",
        },
        MetaNeverSynced => "meta.never_synced" {
            en: "Never synced",
            zh_cn: "尚未同步",
        },
    }
}

pawsh_core::define_catalog! {
    pub catalog CloudSyncCmdKey (namespace = "cmd") {
        PushTitle => "cloud_sync.push.title" {
            en: "Cloud Sync: Push Settings Now",
            zh_cn: "云端同步：立即推送配置",
        },
        PushDesc => "cloud_sync.push.desc" {
            en: "Upload encrypted settings and vault scopes",
            zh_cn: "上传加密配置与保险库数据",
        },
        PullTitle => "cloud_sync.pull.title" {
            en: "Cloud Sync: Pull Settings Now",
            zh_cn: "云端同步：立即拉取配置",
        },
        PullDesc => "cloud_sync.pull.desc" {
            en: "Download and apply settings from cloud sync",
            zh_cn: "拉取并应用云端配置与保险库数据",
        },
        OpenSettingsTitle => "cloud_sync.open_settings.title" {
            en: "Open Cloud Sync Settings",
            zh_cn: "打开云端同步设置",
        },
        OpenSettingsDesc => "cloud_sync.open_settings.desc" {
            en: "Configure sync provider, vault, history, and teams",
            zh_cn: "配置同步服务商、保险库、历史版本与团队",
        },
        OpenHistoryTitle => "cloud_sync.open_history.title" {
            en: "Cloud Sync: Revision History & Rollback",
            zh_cn: "云端同步：历史快照与回滚",
        },
        OpenHistoryDesc => "cloud_sync.open_history.desc" {
            en: "Browse snapshots and roll back changes",
            zh_cn: "查看历史快照并回滚变更",
        },
        OpenConflictDiffTitle => "cloud_sync.open_conflict_diff.title" {
            en: "Cloud Sync: Resolve Sync Conflicts",
            zh_cn: "云端同步：解决同步冲突",
        },
        OpenConflictDiffDesc => "cloud_sync.open_conflict_diff.desc" {
            en: "Compare and merge local and remote changes",
            zh_cn: "对比并合并本地与远端差异",
        },
    }
}

pub const BUNDLES: &[TranslationBundle] = &[
    CloudSyncKey::BUNDLE_EN,
    CloudSyncKey::BUNDLE_ZH_CN,
    CloudSyncCmdKey::BUNDLE_EN,
    CloudSyncCmdKey::BUNDLE_ZH_CN,
];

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
