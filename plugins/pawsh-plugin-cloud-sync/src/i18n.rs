//! Bilingual `en` + `zh-CN` translation bundles for `pawsh.cloud_sync`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    pub catalog CloudSyncKey (namespace = "cloud_sync") {
        TabLabel => "tab.label" {
            en: "Cloud Sync",
            zh_cn: "云端同步",
        },
        SettingsTitle => "settings.title" {
            en: "Encrypted Cloud & Vault Sync",
            zh_cn: "加密云端与保险库同步",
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
            en: "Deriving key & unlocking…",
            zh_cn: "正在派生密钥并解锁…",
        },
        StatusMerging => "status.merging" {
            en: "Applying merged resolution…",
            zh_cn: "正在应用合并结果…",
        },
        StatusRollingBack => "status.rolling_back" {
            en: "Creating backup & rolling back…",
            zh_cn: "正在创建安全备份并回滚…",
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
            en: "Save Encrypted",
            zh_cn: "加密保存凭据",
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
            en: "Review & Merge Conflicts…",
            zh_cn: "查看差异并合并冲突…",
        },
        ActionOpenHistory => "action.open_history" {
            en: "Revision History…",
            zh_cn: "版本历史与回滚…",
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
            en: "Zero-Knowledge Encryption",
            zh_cn: "零知识端到端加密",
        },
        FieldPassphrase => "field.passphrase" {
            en: "Sync Passphrase (min 8 chars)",
            zh_cn: "同步主口令（至少 8 位）",
        },
        PlaceholderPassphrase => "placeholder.passphrase" {
            en: "Master passphrase (never saved to config.toml)",
            zh_cn: "主口令（不写入 config.toml）",
        },
        FieldCipher => "field.cipher" {
            en: "AEAD Cipher",
            zh_cn: "AEAD 加密算法",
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
            en: "Argon2id Strength",
            zh_cn: "Argon2id 派生强度",
        },
        KdfInteractive => "kdf.interactive" {
            en: "Interactive (64 MiB)",
            zh_cn: "标准交互（64 MiB）",
        },
        KdfSensitive => "kdf.sensitive" {
            en: "Sensitive (128 MiB)",
            zh_cn: "高强度敏感（128 MiB）",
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
            en: "Local vault found. Enter passphrase to unlock.",
            zh_cn: "检测到本地保险库，输入口令即可解锁。",
        },
        ToggleRememberCreds => "toggle.remember_creds" {
            en: "Store encrypted provider & team credentials locally",
            zh_cn: "在本地加密保存服务商与团队凭据",
        },
        ToggleRememberCredsDesc => "toggle.remember_creds_desc" {
            en: "Encrypted in credentials.enc (0600); off keeps RAM-only.",
            zh_cn: "加密存至 credentials.enc（0600）；关闭则仅存内存。",
        },
        SectionProvider => "section.provider" {
            en: "Storage Provider",
            zh_cn: "第三方同步服务商",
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
            en: "GitHub Personal Access Token (gist scope)",
            zh_cn: "GitHub 个人访问令牌（需 gist 权限）",
        },
        PlaceholderGithubPat => "placeholder.github_pat" {
            en: "ghp_… or github_pat_…",
            zh_cn: "ghp_… 或 github_pat_…",
        },
        FieldGistId => "field.gist_id" {
            en: "Gist ID (optional)",
            zh_cn: "Gist ID（可选）",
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
            en: "Allow insecure HTTP (trusted LAN only)",
            zh_cn: "允许不安全的 HTTP（仅限可信局域网）",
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
            zh_cn: "区域 (Region)",
        },
        FieldS3Bucket => "field.s3_bucket" {
            en: "Bucket Name",
            zh_cn: "存储桶名称 (Bucket)",
        },
        FieldS3ObjectKey => "field.s3_object_key" {
            en: "Object Key",
            zh_cn: "对象路径 (Key)",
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
            en: "For R2, MinIO, B2, and custom endpoints.",
            zh_cn: "适用于 R2、MinIO、B2 及自定义端点。",
        },
        FieldFolderPath => "field.folder_path" {
            en: "Synced Folder Path",
            zh_cn: "本地 / 网盘同步文件夹路径",
        },
        PlaceholderFolderPath => "placeholder.folder_path" {
            en: "e.g. C:\\Users\\you\\OneDrive\\PawshSync or ~/Library/Mobile Documents/…",
            zh_cn: "例如 OneDrive、iCloud Drive、Dropbox 或 Syncthing 同步目录",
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
            en: "Active theme, acrylic effects, motion, minimap, status bar, and custom themes/*.toml.",
            zh_cn: "当前主题、亚克力背景、动效、小地图、状态栏及自定义 themes/*.toml。",
        },
        ScopePlugins => "scope.plugins" {
            en: "Plugins & SSH Host Metadata",
            zh_cn: "插件与 SSH 主机列表",
        },
        ScopePluginsDesc => "scope.plugins_desc" {
            en: "Enabled plugins, SSH host entries, tab groups, rules, and notifications.",
            zh_cn: "插件启用状态、SSH 主机配置、标签分组、高亮规则与通知。",
        },
        SectionVault => "section.vault" {
            en: "Encrypted Credential & Snippet Vault (Opt-In)",
            zh_cn: "加密凭据与片段保险库（可选启用）",
        },
        ScopeEncryptedVault => "scope.encrypted_vault" {
            en: "Enable End-to-End Encrypted Vault Sync",
            zh_cn: "启用端到端加密保险库同步",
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
            en: "Auto-push on settings change",
            zh_cn: "配置修改后自动推送",
        },
        ConflictBanner => "conflict.banner" (fn conflict_banner(device, rev, time)) {
            en: "Remote changed on {device} (rev {rev}, {time}). Review diffs, pull, or overwrite.",
            zh_cn: "远端已由 {device} 更新（版本 {rev}，{time}）。请查看差异、拉取或覆盖。",
        },
        ConflictModalTitle => "conflict.modal.title" {
            en: "Resolve Sync Conflicts",
            zh_cn: "字段级同步冲突合并",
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
            en: "Apply Merged Resolution",
            zh_cn: "应用合并方案",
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
            en: "Revision History & Safe Rollback",
            zh_cn: "历史快照与安全回滚",
        },
        HistoryModalSubtitle => "history.modal.subtitle" (fn history_modal_subtitle(vault, count)) {
            en: "{vault} · {count, plural, one {# snapshot} other {# snapshots}}",
            zh_cn: "{vault} · {count} 个快照",
        },
        HistoryEmpty => "history.empty" {
            en: "No encrypted snapshots recorded yet. Push, pull, or click Save Snapshot to create one.",
            zh_cn: "暂无历史加密快照。执行推送、拉取或点击“创建快照”后将在此展示。",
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
            en: "Confirm Safe Rollback",
            zh_cn: "确认安全回滚",
        },
        HistoryRollbackWarning => "history.rollback_warning" (fn history_rollback_warning(rev, time)) {
            en: "Creates a backup before rolling back to rev {rev} ({time}).",
            zh_cn: "回滚至版本 {rev}（{time}）前会自动创建备份。",
        },
        HistoryInspectedTitle => "history.inspected_title" {
            en: "Inspected Snapshot Preview",
            zh_cn: "快照内容预览",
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
            en: "Create / Join Team Vault",
            zh_cn: "创建 / 加入团队保险库",
        },
        TeamEmpty => "team.empty" {
            en: "No team vaults configured.",
            zh_cn: "尚未配置团队保险库。",
        },
        TeamRoleReadOnly => "team.role.read_only" {
            en: "Read-Only",
            zh_cn: "只读 (Read-Only)",
        },
        TeamRoleReadWrite => "team.role.read_write" {
            en: "Read-Write",
            zh_cn: "读写 (Read-Write)",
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
            en: "Team Vault ID (namespace slug)",
            zh_cn: "团队 Vault ID（命名空间标识）",
        },
        TeamPlaceholderVaultId => "team.placeholder.vault_id" {
            en: "e.g. sre-prod (paste ID to join existing)",
            zh_cn: "例如：sre-prod（粘贴已有 ID 即可加入）",
        },
        TeamFieldPassphrase => "team.field.passphrase" {
            en: "Team Shared Passphrase (min 8 chars)",
            zh_cn: "团队共享主口令（至少 8 位）",
        },
        TeamPlaceholderPassphrase => "team.placeholder.passphrase" {
            en: "Team passphrase (never saved to config.toml)",
            zh_cn: "团队口令（不写入 config.toml）",
        },
        TeamFieldRole => "team.field.role" {
            en: "Access Policy / Role",
            zh_cn: "访问权限角色",
        },
        TeamFieldCategories => "team.field.categories" {
            en: "Synced Team Categories",
            zh_cn: "团队同步类别",
        },
        TeamFieldFolderOverride => "team.field.folder_override" {
            en: "Optional Folder Override (Sync Folder provider)",
            zh_cn: "可选文件夹覆盖（同步文件夹服务商）",
        },
        TeamPlaceholderFolderOverride => "team.placeholder.folder_override" {
            en: "Leave empty to inherit personal folder",
            zh_cn: "留空则复用个人同步目录",
        },
        TeamFieldGistOverride => "team.field.gist_override" {
            en: "Optional Shared Gist ID (GitHub Gist provider)",
            zh_cn: "可选共享 Gist ID（GitHub Gist 服务商）",
        },
        TeamPlaceholderGistOverride => "team.placeholder.gist_override" {
            en: "Leave empty to inherit personal gist",
            zh_cn: "留空则复用个人 Gist",
        },
        TeamUnlockPlaceholder => "team.unlock_placeholder" {
            en: "Enter team passphrase…",
            zh_cn: "输入团队保险库口令…",
        },
        MetaLastSync => "meta.last_sync" (fn meta_last_sync(time, rev)) {
            en: "Last sync: {time} (rev {rev})",
            zh_cn: "上次同步：{time}（版本 {rev}）",
        },
        MetaNeverSynced => "meta.never_synced" {
            en: "Never synced yet",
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
            en: "Encrypt and upload Pawsh settings and opted-in vault scopes to the configured cloud sync provider",
            zh_cn: "将当前 Pawsh 配置及已启用的加密保险库范围加密并上传至第三方同步服务商",
        },
        PullTitle => "cloud_sync.pull.title" {
            en: "Cloud Sync: Pull Settings Now",
            zh_cn: "云端同步：立即拉取配置",
        },
        PullDesc => "cloud_sync.pull.desc" {
            en: "Download, decrypt, and live-apply Pawsh settings and vault scopes from the cloud sync provider",
            zh_cn: "从第三方同步服务商拉取、解密并即时应用 Pawsh 配置与保险库数据",
        },
        OpenSettingsTitle => "cloud_sync.open_settings.title" {
            en: "Open Cloud Sync Settings",
            zh_cn: "打开云端同步设置",
        },
        OpenSettingsDesc => "cloud_sync.open_settings.desc" {
            en: "Configure zero-knowledge encrypted settings sync, credential vault, revision history, and team vaults",
            zh_cn: "配置零知识加密云端同步、加密凭据保险库、历史版本与共享团队保险库",
        },
        OpenHistoryTitle => "cloud_sync.open_history.title" {
            en: "Cloud Sync: Revision History & Rollback",
            zh_cn: "云端同步：历史快照与回滚",
        },
        OpenHistoryDesc => "cloud_sync.open_history.desc" {
            en: "Inspect bounded encrypted revision snapshots and perform one-click safe rollback",
            zh_cn: "查看本地加密历史快照并执行带安全备份的一键回滚",
        },
        OpenConflictDiffTitle => "cloud_sync.open_conflict_diff.title" {
            en: "Cloud Sync: Resolve Sync Conflicts",
            zh_cn: "云端同步：解决同步冲突",
        },
        OpenConflictDiffDesc => "cloud_sync.open_conflict_diff.desc" {
            en: "Open the interactive side-by-side field-level conflict resolution diff modal",
            zh_cn: "打开交互式字段级本地/远端冲突对比与合并窗口",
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
        assert_eq!(
            zh_snap.fmt(CloudSyncKey::history_summary(1usize, 32usize)),
            "本地保留 1 个快照（上限 32 个）。"
        );
    }
}
