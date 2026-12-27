//! English (`en`) and Simplified Chinese (`zh-CN`) translation catalogs for `pawsh.sftp`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    /// Compile-time typed translation keys for `pawsh.sftp` (`sftp.*` namespace).
    pub catalog SftpKey (namespace = "sftp") {
        Title => "title" {
            en: "SFTP Files",
            zh_cn: "SFTP 文件",
        },
        DrawerTitle => "drawer.title" {
            en: "SFTP Browser",
            zh_cn: "SFTP 文件浏览器",
        },
        ModeBound => "mode.bound" {
            en: "Bound",
            zh_cn: "绑定会话",
        },
        ModeStandalone => "mode.standalone" {
            en: "Standalone",
            zh_cn: "独立连接",
        },
        StatusDisconnected => "status.disconnected" {
            en: "Disconnected",
            zh_cn: "未连接",
        },
        StatusConnecting => "status.connecting" (fn status_connecting(host)) {
            en: "Connecting to {host}…",
            zh_cn: "正在连接到 {host}…",
        },
        StatusConnected => "status.connected" (fn status_connected(host)) {
            en: "Connected · {host}",
            zh_cn: "已连接 · {host}",
        },
        StatusReconnecting => "status.reconnecting" {
            en: "Reconnecting…",
            zh_cn: "正在重连…",
        },
        StatusError => "status.error" (fn status_error(error)) {
            en: "Error: {error}",
            zh_cn: "错误：{error}",
        },
        ActionConnect => "action.connect" {
            en: "Connect",
            zh_cn: "连接",
        },
        ActionDisconnect => "action.disconnect" {
            en: "Disconnect",
            zh_cn: "断开",
        },
        ActionRefresh => "action.refresh" {
            en: "Refresh",
            zh_cn: "刷新",
        },
        ActionUp => "action.up" {
            en: "Up",
            zh_cn: "上一级",
        },
        ActionHome => "action.home" {
            en: "Home",
            zh_cn: "主目录",
        },
        ActionHiddenShow => "action.hidden_show" {
            en: "Show Hidden",
            zh_cn: "隐藏文件：显示",
        },
        ActionHiddenHide => "action.hidden_hide" {
            en: "Hide Hidden",
            zh_cn: "隐藏文件：不显示",
        },
        ActionFollowOn => "action.follow_on" {
            en: "Following Active SSH",
            zh_cn: "跟随当前 SSH",
        },
        ActionFollowOff => "action.follow_off" {
            en: "Locked to Session",
            zh_cn: "已锁定当前会话",
        },
        ActionFollowCwdOn => "action.follow_cwd_on" {
            en: "Follow Directory: On",
            zh_cn: "跟随终端目录：开",
        },
        ActionFollowCwdOff => "action.follow_cwd_off" {
            en: "Follow Directory: Off",
            zh_cn: "跟随终端目录：关",
        },
        ActionPopoutWindow => "action.popout_window" {
            en: "Pop Out Window",
            zh_cn: "弹出独立窗口",
        },
        ActionOpenTab => "action.open_tab" {
            en: "Open Tab",
            zh_cn: "标签页打开",
        },
        ActionDockDrawer => "action.dock_drawer" {
            en: "Dock to SSH",
            zh_cn: "停靠到 SSH 窗口",
        },
        ActionUpload => "action.upload" {
            en: "Upload →",
            zh_cn: "上传 →",
        },
        ActionDownload => "action.download" {
            en: "← Download",
            zh_cn: "← 下载",
        },
        ActionUploadPath => "action.upload_path" {
            en: "Upload File…",
            zh_cn: "上传文件…",
        },
        ActionNewFolder => "action.new_folder" {
            en: "New Folder",
            zh_cn: "新建文件夹",
        },
        ActionRename => "action.rename" {
            en: "Rename",
            zh_cn: "重命名",
        },
        ActionChmod => "action.chmod" {
            en: "Chmod",
            zh_cn: "修改权限",
        },
        ActionDelete => "action.delete" {
            en: "Delete",
            zh_cn: "删除",
        },
        ActionConfirmDelete => "action.confirm_delete" {
            en: "Confirm Delete",
            zh_cn: "确认删除",
        },
        ActionCancel => "action.cancel" {
            en: "Cancel",
            zh_cn: "取消",
        },
        ActionApply => "action.apply" {
            en: "Apply",
            zh_cn: "应用",
        },
        ActionClearFinished => "action.clear_finished" {
            en: "Clear Finished",
            zh_cn: "清除已完成",
        },
        ActionResume => "action.resume" {
            en: "Resume",
            zh_cn: "继续传输",
        },
        ActionPreview => "action.preview" {
            en: "Preview",
            zh_cn: "预览",
        },
        ActionEditExternal => "action.edit_external" {
            en: "External Editor",
            zh_cn: "外部编辑器",
        },
        ActionConfigureEditor => "action.configure_editor" {
            en: "Editor",
            zh_cn: "编辑器",
        },
        ActionRemoteSearch => "action.remote_search" {
            en: "Remote Search",
            zh_cn: "远程搜索",
        },
        ActionPinBookmark => "action.pin_bookmark" {
            en: "Pin Folder",
            zh_cn: "收藏目录",
        },
        ActionUnpinBookmark => "action.unpin_bookmark" {
            en: "Unpin Folder",
            zh_cn: "取消收藏",
        },
        ActionStageDownload => "action.stage_download" {
            en: "Save to Folder…",
            zh_cn: "下载到文件夹…",
        },
        PaneLocal => "pane.local" {
            en: "Local Files",
            zh_cn: "本地文件",
        },
        PaneRemote => "pane.remote" {
            en: "Remote SFTP",
            zh_cn: "远程 SFTP",
        },
        ColName => "col.name" {
            en: "Name",
            zh_cn: "名称",
        },
        ColSize => "col.size" {
            en: "Size",
            zh_cn: "大小",
        },
        ColPerms => "col.perms" {
            en: "Permissions",
            zh_cn: "权限",
        },
        ColModified => "col.modified" {
            en: "Modified",
            zh_cn: "修改时间",
        },
        PlaceholderQuickConnect => "placeholder.quick_connect" {
            en: "user@host[:port]",
            zh_cn: "user@host[:port]",
        },
        PlaceholderSearch => "placeholder.search" {
            en: "Filter files…",
            zh_cn: "筛选文件…",
        },
        PlaceholderNewFolder => "placeholder.new_folder" {
            en: "New folder name…",
            zh_cn: "输入新文件夹名称…",
        },
        PlaceholderRename => "placeholder.rename" {
            en: "New name…",
            zh_cn: "输入新名称…",
        },
        PlaceholderChmod => "placeholder.chmod" {
            en: "Octal mode (e.g. 0755)…",
            zh_cn: "八进制权限（例如 0755）…",
        },
        PlaceholderUploadPath => "placeholder.upload_path" {
            en: "Local file or folder path…",
            zh_cn: "输入本地文件或目录路径…",
        },
        PlaceholderLocalPath => "placeholder.local_path" {
            en: "Local directory path…",
            zh_cn: "本地目录路径…",
        },
        PlaceholderRemotePath => "placeholder.remote_path" {
            en: "Remote path…",
            zh_cn: "远程目录路径…",
        },
        PlaceholderExternalEditor => "placeholder.external_editor" {
            en: "Editor command (e.g. code --wait)…",
            zh_cn: "编辑器命令（如 code --wait）…",
        },
        PlaceholderRemoteSearchName => "placeholder.remote_search_name" {
            en: "Filename pattern…",
            zh_cn: "文件名模式…",
        },
        PlaceholderRemoteSearchContent => "placeholder.remote_search_content" {
            en: "File content…",
            zh_cn: "文件内容…",
        },
        PlaceholderBookmarkLabel => "placeholder.bookmark_label" {
            en: "Bookmark label…",
            zh_cn: "书签名称…",
        },
        PlaceholderStageFolder => "placeholder.stage_folder" {
            en: "Local destination folder path…",
            zh_cn: "本地目标文件夹路径…",
        },
        SavedHosts => "saved_hosts" {
            en: "Saved Hosts",
            zh_cn: "已保存主机",
        },
        LiveSessions => "live_sessions" {
            en: "Active SSH Sessions",
            zh_cn: "活动 SSH 会话",
        },
        EmptyNoSsh => "empty.no_ssh" {
            en: "Select an SSH session or connect below.",
            zh_cn: "选择活动 SSH 会话，或在下方建立连接。",
        },
        EmptyStandalone => "empty.standalone" {
            en: "Connect to a host or pick one below.",
            zh_cn: "连接主机或在下方选择已保存主机。",
        },
        EmptyDir => "empty.dir" {
            en: "Folder is empty",
            zh_cn: "目录为空",
        },
        EmptyNoMatches => "empty.no_matches" {
            en: "No matching entries",
            zh_cn: "无匹配项",
        },
        Loading => "loading" {
            en: "Loading…",
            zh_cn: "加载中…",
        },
        DeletePrompt => "delete_prompt" (fn delete_prompt(name)) {
            en: "Delete '{name}' permanently?",
            zh_cn: "确定永久删除“{name}”？",
        },
        QueueTitle => "queue.title" {
            en: "Transfers",
            zh_cn: "传输队列",
        },
        QueueActive => "queue.active" (fn queue_active(count)) {
            en: "{count} active",
            zh_cn: "{count} 个进行中",
        },
        QueueEmpty => "queue.empty" {
            en: "No transfers yet",
            zh_cn: "暂无传输任务",
        },
        QueueQueued => "queue.queued" {
            en: "Queued",
            zh_cn: "等待中",
        },
        QueueCompleted => "queue.completed" {
            en: "Done",
            zh_cn: "已完成",
        },
        QueueSkipped => "queue.skipped" {
            en: "Skipped",
            zh_cn: "已跳过",
        },
        QueueCancelled => "queue.cancelled" {
            en: "Cancelled",
            zh_cn: "已取消",
        },
        QueueFailed => "queue.failed" {
            en: "Failed",
            zh_cn: "失败",
        },
        QueueResumedFrom => "queue.resumed_from" (fn queue_resumed_from(offset)) {
            en: "Resumed @ {offset}",
            zh_cn: "断点续传 @ {offset}",
        },
        TitlebarTooltip => "titlebar.tooltip" {
            en: "SFTP",
            zh_cn: "SFTP",
        },
        NoticeAttached => "notice.attached" {
            en: "Attached to SSH session",
            zh_cn: "已绑定 SSH 会话",
        },
        NoticeReopened => "notice.reopened" {
            en: "SFTP reconnected",
            zh_cn: "SFTP 已重连",
        },
        NoticeUploaded => "notice.uploaded" (fn notice_uploaded(name)) {
            en: "Uploaded {name}",
            zh_cn: "已上传 {name}",
        },
        NoticeDownloaded => "notice.downloaded" (fn notice_downloaded(name)) {
            en: "Downloaded {name}",
            zh_cn: "已下载 {name}",
        },
        NoticeSkipped => "notice.skipped" (fn notice_skipped(name)) {
            en: "Skipped {name}",
            zh_cn: "已跳过 {name}",
        },
        NoticeMkdir => "notice.mkdir" (fn notice_mkdir(name)) {
            en: "Created folder {name}",
            zh_cn: "已创建文件夹 {name}",
        },
        NoticeRenamed => "notice.renamed" (fn notice_renamed(name)) {
            en: "Renamed to {name}",
            zh_cn: "已重命名为 {name}",
        },
        NoticeDeleted => "notice.deleted" (fn notice_deleted(name)) {
            en: "Deleted {name}",
            zh_cn: "已删除 {name}",
        },
        NoticeChmod => "notice.chmod" (fn notice_chmod(mode)) {
            en: "Updated permissions to {mode}",
            zh_cn: "权限已更新为 {mode}",
        },
        NoticeFollowedCwd => "notice.followed_cwd" (fn notice_followed_cwd(path)) {
            en: "Followed terminal directory {path}",
            zh_cn: "已跟随终端目录 {path}",
        },
        NoticeEditOpened => "notice.edit_opened" (fn notice_edit_opened(name)) {
            en: "Opened {name} in external editor",
            zh_cn: "已在外部编辑器打开 {name}",
        },
        NoticeEditUploaded => "notice.edit_uploaded" (fn notice_edit_uploaded(name)) {
            en: "Auto-uploaded changes to {name}",
            zh_cn: "已自动上传 {name} 的修改",
        },
        NoticeEditConflict => "notice.edit_conflict" (fn notice_edit_conflict(name)) {
            en: "{name} changed on server. Force upload or close.",
            zh_cn: "{name} 已在服务端修改，请强制上传或关闭。",
        },
        NoticeEditClosed => "notice.edit_closed" (fn notice_edit_closed(name)) {
            en: "Stopped watching {name}",
            zh_cn: "已停止监听 {name}",
        },
        NoticePreviewSaved => "notice.preview_saved" (fn notice_preview_saved(name)) {
            en: "Saved {name}",
            zh_cn: "已保存 {name}",
        },
        NoticeEditorUpdated => "notice.editor_updated" {
            en: "Updated external editor command",
            zh_cn: "已更新外部编辑器配置",
        },
        NoticeBookmarkAdded => "notice.bookmark_added" (fn notice_bookmark_added(name)) {
            en: "Pinned bookmark '{name}'",
            zh_cn: "已收藏目录“{name}”",
        },
        NoticeBookmarkRemoved => "notice.bookmark_removed" {
            en: "Removed bookmark",
            zh_cn: "已移除书签",
        },
        NoticeBookmarkRenamed => "notice.bookmark_renamed" (fn notice_bookmark_renamed(name)) {
            en: "Renamed bookmark to '{name}'",
            zh_cn: "已将书签重命名为“{name}”",
        },
        NoticeDragDownloadStarted => "notice.drag_download_started" (fn notice_drag_download_started(name, dir)) {
            en: "Downloading {name} to {dir}",
            zh_cn: "正在下载 {name} 到 {dir}",
        },
        TooltipClose => "tooltip.close" {
            en: "Close SFTP Drawer",
            zh_cn: "关闭 SFTP 抽屉",
        },
        TooltipEditPath => "tooltip.edit_path" {
            en: "Edit Remote Path",
            zh_cn: "编辑远程路径",
        },
        TooltipSearch => "tooltip.search" {
            en: "Filter Files",
            zh_cn: "筛选文件",
        },
        TooltipRemoteSearch => "tooltip.remote_search" {
            en: "Remote Search",
            zh_cn: "远程搜索",
        },
        TooltipCancelTransfer => "tooltip.cancel_transfer" {
            en: "Cancel Transfer",
            zh_cn: "取消传输",
        },
        TooltipResumeTransfer => "tooltip.resume_transfer" {
            en: "Resume",
            zh_cn: "继续传输",
        },
        TooltipRefreshLocal => "tooltip.refresh_local" {
            en: "Refresh Local Files",
            zh_cn: "刷新本地文件",
        },
        TooltipRefreshRemote => "tooltip.refresh_remote" {
            en: "Refresh Remote Files",
            zh_cn: "刷新远程文件",
        },
        TooltipOpenFolder => "tooltip.open_folder" {
            en: "Open Folder",
            zh_cn: "打开文件夹",
        },
        TooltipUpload => "tooltip.upload" {
            en: "Upload",
            zh_cn: "上传",
        },
        TooltipDownload => "tooltip.download" {
            en: "Download",
            zh_cn: "下载",
        },
        TooltipPreview => "tooltip.preview" {
            en: "Preview / Quick Edit",
            zh_cn: "预览 / 快速编辑",
        },
        TooltipEditExternal => "tooltip.edit_external" {
            en: "Open in External Editor",
            zh_cn: "在外部编辑器中打开",
        },
        TooltipRenameBookmark => "tooltip.rename_bookmark" {
            en: "Rename Bookmark",
            zh_cn: "重命名书签",
        },
        TooltipRemoveBookmark => "tooltip.remove_bookmark" {
            en: "Remove Bookmark",
            zh_cn: "删除书签",
        },
        TooltipConflictPolicy => "tooltip.conflict_policy" {
            en: "Conflict Policy",
            zh_cn: "冲突处理",
        },
        // Transfer Conflict Modal
        ConflictTitle => "conflict.title" {
            en: "File Transfer Conflict",
            zh_cn: "文件传输冲突",
        },
        ConflictSubtitleUpload => "conflict.subtitle_upload" {
            en: "Remote file already exists",
            zh_cn: "远程已存在同名文件",
        },
        ConflictSubtitleDownload => "conflict.subtitle_download" {
            en: "Local file already exists",
            zh_cn: "本地已存在同名文件",
        },
        ConflictSource => "conflict.source" {
            en: "Source",
            zh_cn: "源文件",
        },
        ConflictExisting => "conflict.existing" {
            en: "Existing",
            zh_cn: "已有文件",
        },
        ConflictApplyAll => "conflict.apply_all" {
            en: "Apply to all remaining conflicts",
            zh_cn: "应用到后续所有冲突",
        },
        ConflictOverwrite => "conflict.overwrite" {
            en: "Overwrite",
            zh_cn: "覆盖",
        },
        ConflictOverwriteNewer => "conflict.overwrite_newer" {
            en: "Overwrite if Newer",
            zh_cn: "仅覆盖较旧文件",
        },
        ConflictRename => "conflict.rename" {
            en: "Rename",
            zh_cn: "自动重命名",
        },
        ConflictSkip => "conflict.skip" {
            en: "Skip",
            zh_cn: "跳过",
        },
        ConflictPolicyAsk => "conflict.policy.ask" {
            en: "Conflict: Ask",
            zh_cn: "冲突：询问",
        },
        ConflictPolicyOverwrite => "conflict.policy.overwrite" {
            en: "Conflict: Overwrite",
            zh_cn: "冲突：覆盖",
        },
        ConflictPolicyOverwriteNewer => "conflict.policy.overwrite_newer" {
            en: "Conflict: Newer",
            zh_cn: "冲突：较新覆盖",
        },
        ConflictPolicyRename => "conflict.policy.rename" {
            en: "Conflict: Rename",
            zh_cn: "冲突：重命名",
        },
        ConflictPolicySkip => "conflict.policy.skip" {
            en: "Conflict: Skip",
            zh_cn: "冲突：跳过",
        },
        // Remote Edit Strip
        EditWatching => "edit.watching" (fn edit_watching(name)) {
            en: "Watching {name}",
            zh_cn: "监听中 {name}",
        },
        EditUploading => "edit.uploading" (fn edit_uploading(name)) {
            en: "Uploading {name}…",
            zh_cn: "正在上传 {name}…",
        },
        EditSynced => "edit.synced" (fn edit_synced(name)) {
            en: "Synced {name}",
            zh_cn: "已同步 {name}",
        },
        EditConflict => "edit.conflict" (fn edit_conflict(name)) {
            en: "Server Conflict · {name}",
            zh_cn: "服务端冲突 · {name}",
        },
        EditSyncNow => "edit.sync_now" {
            en: "Sync",
            zh_cn: "立即同步",
        },
        EditForceUpload => "edit.force_upload" {
            en: "Force Upload",
            zh_cn: "强制覆盖",
        },
        EditCloseSession => "edit.close_session" {
            en: "Done",
            zh_cn: "完成",
        },
        // Preview & Quick-Edit Modal
        PreviewTitle => "preview.title" (fn preview_title(name)) {
            en: "Preview · {name}",
            zh_cn: "预览 · {name}",
        },
        PreviewDirty => "preview.dirty" {
            en: "Unsaved changes",
            zh_cn: "有未保存更改",
        },
        PreviewClean => "preview.clean" {
            en: "Saved",
            zh_cn: "已保存",
        },
        PreviewEditMode => "preview.edit_mode" {
            en: "Quick Edit",
            zh_cn: "快速编辑",
        },
        PreviewReadMode => "preview.read_mode" {
            en: "Read Only",
            zh_cn: "只读预览",
        },
        PreviewSave => "preview.save" {
            en: "Save to Remote",
            zh_cn: "保存到远程",
        },
        PreviewSaving => "preview.saving" {
            en: "Saving…",
            zh_cn: "正在保存…",
        },
        PreviewRevert => "preview.revert" {
            en: "Revert",
            zh_cn: "还原更改",
        },
        PreviewClose => "preview.close" {
            en: "Close",
            zh_cn: "关闭",
        },
        PreviewBinaryNotice => "preview.binary_notice" {
            en: "Binary file — download or open externally.",
            zh_cn: "二进制文件，请下载或用外部编辑器打开。",
        },
        PreviewEditHint => "preview.edit_hint" {
            en: "Type directly to edit · Ctrl/Cmd+S to save · Esc to close",
            zh_cn: "直接输入即可编辑 · Ctrl/Cmd+S 保存 · Esc 关闭",
        },
        // Remote Search Panel
        RsearchTitle => "rsearch.title" {
            en: "Remote Search",
            zh_cn: "远程搜索",
        },
        RsearchRun => "rsearch.run" {
            en: "Search",
            zh_cn: "搜索",
        },
        RsearchStop => "rsearch.stop" {
            en: "Stop",
            zh_cn: "停止",
        },
        RsearchModeSubstring => "rsearch.mode.substring" {
            en: "Substring",
            zh_cn: "子串",
        },
        RsearchModeGlob => "rsearch.mode.glob" {
            en: "Glob",
            zh_cn: "通配符",
        },
        RsearchModeRegex => "rsearch.mode.regex" {
            en: "Regex",
            zh_cn: "正则",
        },
        RsearchCaseSensitive => "rsearch.case_sensitive" {
            en: "Aa",
            zh_cn: "区分大小写",
        },
        RsearchHidden => "rsearch.hidden" {
            en: "Hidden",
            zh_cn: "隐藏文件",
        },
        RsearchFilenameBtn => "rsearch.filename_btn" {
            en: "Name",
            zh_cn: "文件名",
        },
        RsearchContentBtn => "rsearch.content_btn" {
            en: "Content",
            zh_cn: "内容",
        },
        RsearchScanning => "rsearch.scanning" {
            en: "Searching…",
            zh_cn: "正在搜索…",
        },
        RsearchStats => "rsearch.stats" (fn rsearch_stats(matches, dirs, files)) {
            en: "{matches, plural, one {# match} other {# matches}} · {dirs, plural, one {# dir} other {# dirs}} · {files, plural, one {# file} other {# files}}",
            zh_cn: "{matches} 项匹配 · {dirs} 个目录 · {files} 个文件",
        },
        RsearchTruncated => "rsearch.truncated" {
            en: "Truncated",
            zh_cn: "已达上限",
        },
        RsearchCancelled => "rsearch.cancelled" {
            en: "Cancelled",
            zh_cn: "已取消",
        },
        RsearchEmpty => "rsearch.empty" {
            en: "No remote matches found",
            zh_cn: "未找到匹配的远程文件",
        },
        RsearchJump => "rsearch.jump" {
            en: "Jump",
            zh_cn: "跳转",
        },
        // Bookmarks & Drag-Out
        BookmarksTitle => "bookmarks.title" {
            en: "Bookmarks",
            zh_cn: "书签",
        },
        DragHint => "drag.hint" (fn drag_hint(dir)) {
            en: "Drop to download to {dir}",
            zh_cn: "松开即可下载至 {dir}",
        },
        DragBadge => "drag.badge" (fn drag_badge(name)) {
            en: "Drag to local folder · {name}",
            zh_cn: "拖拽到本地文件夹 · {name}",
        },
        DragDrawerZone => "drag.drawer_zone" {
            en: "Drop remote item here to download",
            zh_cn: "拖放远程文件到此处即可下载",
        },
        // Errors & Timeouts
        ErrorRequestTimeout => "error.request_timeout" (fn error_request_timeout(op, secs)) {
            en: "SFTP {op} timed out after {secs}s",
            zh_cn: "SFTP {op} 请求超时（{secs} 秒）",
        },
        // Preferences -> SFTP Settings Tab
        SettingsTabLabel => "settings.tab_label" {
            en: "SFTP",
            zh_cn: "SFTP",
        },
        SettingsSectionConnection => "settings.section.connection" {
            en: "Connection & Timeouts",
            zh_cn: "连接与超时",
        },
        SettingsSectionBehavior => "settings.section.behavior" {
            en: "Transfers & Behavior",
            zh_cn: "传输与行为",
        },
        SettingsReset => "settings.reset" {
            en: "Reset Defaults",
            zh_cn: "恢复默认",
        },
        SettingsTimeoutTitle => "settings.timeout.title" {
            en: "Request Timeout",
            zh_cn: "请求超时时间",
        },
        SettingsTimeoutSubtitle => "settings.timeout.subtitle" {
            en: "Maximum wait time per SFTP request before failing instead of hanging (5–300s).",
            zh_cn: "单个 SFTP 请求的最长等待时间，超时后立即报错而非无限挂起（5–300 秒）。",
        },
        SettingsTimeoutValue => "settings.timeout.value" (fn settings_timeout_value(secs)) {
            en: "{secs} s",
            zh_cn: "{secs} 秒",
        },
        SettingsTimeoutDecrease => "settings.timeout.decrease" {
            en: "Decrease timeout",
            zh_cn: "减少超时时间",
        },
        SettingsTimeoutIncrease => "settings.timeout.increase" {
            en: "Increase timeout",
            zh_cn: "增加超时时间",
        },
        SettingsConflictTitle => "settings.conflict.title" {
            en: "Transfer Conflict Policy",
            zh_cn: "文件冲突处理策略",
        },
        SettingsConflictSubtitle => "settings.conflict.subtitle" {
            en: "Default behavior when a destination file already exists during upload or download.",
            zh_cn: "上传或下载遇到同名文件时的默认处理方式。",
        },
        SettingsFollowSshTitle => "settings.follow_ssh.title" {
            en: "Follow Active SSH Session",
            zh_cn: "跟随当前活动 SSH 会话",
        },
        SettingsFollowSshSubtitle => "settings.follow_ssh.subtitle" {
            en: "Automatically bind the SFTP drawer to whichever SSH terminal tab is active.",
            zh_cn: "自动将 SFTP 侧边栏绑定到当前聚焦的 SSH 终端会话。",
        },
        SettingsFollowCwdTitle => "settings.follow_cwd.title" {
            en: "Follow Terminal Directory",
            zh_cn: "跟随终端当前目录",
        },
        SettingsFollowCwdSubtitle => "settings.follow_cwd.subtitle" {
            en: "Keep the bound SFTP file browser synchronized with your SSH shell working directory.",
            zh_cn: "自动使绑定的 SFTP 文件浏览器与 SSH 终端当前工作目录保持同步。",
        },
        SettingsShowHiddenTitle => "settings.show_hidden.title" {
            en: "Show Hidden Files",
            zh_cn: "显示隐藏文件",
        },
        SettingsShowHiddenSubtitle => "settings.show_hidden.subtitle" {
            en: "Display dotfiles and hidden directories in both local and remote panes.",
            zh_cn: "在本地和远程文件列表中显示以点开头的隐藏文件与目录。",
        },
        SettingsAutoUploadTitle => "settings.auto_upload.title" {
            en: "Auto-Upload External Edits",
            zh_cn: "自动上传外部编辑器修改",
        },
        SettingsAutoUploadSubtitle => "settings.auto_upload.subtitle" {
            en: "Automatically sync saved changes back to the remote server when editing remotely.",
            zh_cn: "使用外部编辑器保存远程文件时自动将更改同步回服务器。",
        },
        // P4.2: Parallel Transfers, ETA, Total Progress & History
        SettingsParallelTitle => "settings.parallel.title" {
            en: "Max Parallel Transfers",
            zh_cn: "最大并行传输数",
        },
        SettingsParallelSubtitle => "settings.parallel.subtitle" {
            en: "Maximum number of files uploaded or downloaded simultaneously over a single SFTP session (1–8).",
            zh_cn: "单个 SFTP 会话允许同时上传或下载的最大文件并发数（1–8）。",
        },
        SettingsParallelValue => "settings.parallel.value" (fn settings_parallel_value(count)) {
            en: "{count} concurrent",
            zh_cn: "{count} 个并行",
        },
        SettingsParallelDecrease => "settings.parallel.decrease" {
            en: "Decrease parallel transfers",
            zh_cn: "减少并行传输数",
        },
        SettingsParallelIncrease => "settings.parallel.increase" {
            en: "Increase parallel transfers",
            zh_cn: "增加并行传输数",
        },
        QueueTabActive => "queue.tab.active" {
            en: "Queue",
            zh_cn: "队列",
        },
        QueueTabHistory => "queue.tab.history" {
            en: "History",
            zh_cn: "历史记录",
        },
        QueueEta => "queue.eta" (fn queue_eta(eta)) {
            en: "ETA {eta}",
            zh_cn: "剩余 {eta}",
        },
        QueueAutoResuming => "queue.auto_resuming" (fn queue_auto_resuming(attempt, max)) {
            en: "Auto-resuming ({attempt}/{max})…",
            zh_cn: "正在自动续传（{attempt}/{max}）…",
        },
        QueueTotalSummary => "queue.total_summary" (fn queue_total_summary(done_files, total_files, done_bytes, total_bytes)) {
            en: "{done_files}/{total_files} files · {done_bytes} / {total_bytes}",
            zh_cn: "{done_files}/{total_files} 个文件 · {done_bytes} / {total_bytes}",
        },
        HistoryEmpty => "history.empty" {
            en: "No transfer history yet",
            zh_cn: "暂无传输历史记录",
        },
        HistoryClear => "history.clear" {
            en: "Clear History",
            zh_cn: "清空历史",
        },
        HistoryRetry => "history.retry" {
            en: "Retry Transfer",
            zh_cn: "重新传输",
        },
        // P4.2: Folder Compare & 1-Way / 2-Way Sync
        ActionCompareSync => "action.compare_sync" {
            en: "Compare & Sync",
            zh_cn: "目录对比与同步",
        },
        CompareTitle => "compare.title" {
            en: "Folder Compare & Sync (Dry-Run Preview)",
            zh_cn: "目录对比与同步（预览确认）",
        },
        CompareDirUpload => "compare.dir.upload" {
            en: "1-Way Upload →",
            zh_cn: "单向本地 → 远程",
        },
        CompareDirDownload => "compare.dir.download" {
            en: "← 1-Way Download",
            zh_cn: "← 单向远程 → 本地",
        },
        CompareDirTwoWay => "compare.dir.two_way" {
            en: "2-Way Sync",
            zh_cn: "双向同步",
        },
        CompareMethodSizeMtime => "compare.method.size_mtime" {
            en: "Size + Time (±2s)",
            zh_cn: "大小 + 修改时间（±2s）",
        },
        CompareMethodHash => "compare.method.hash" {
            en: "SHA-256 Hash",
            zh_cn: "SHA-256 哈希校验",
        },
        CompareRescan => "compare.rescan" {
            en: "Compare",
            zh_cn: "重新对比",
        },
        CompareScanning => "compare.scanning" {
            en: "Comparing local and remote directories…",
            zh_cn: "正在对比本地与远程目录…",
        },
        CompareEmpty => "compare.empty" {
            en: "Directories are empty or identical",
            zh_cn: "目录为空或完全一致",
        },
        CompareSelectAll => "compare.select_all" {
            en: "Select All",
            zh_cn: "全选",
        },
        CompareSelectNone => "compare.select_none" {
            en: "Deselect All",
            zh_cn: "全不选",
        },
        CompareExecute => "compare.execute" {
            en: "Execute Sync",
            zh_cn: "执行同步",
        },
        CompareExecuting => "compare.executing" {
            en: "Queueing Sync…",
            zh_cn: "正在加入同步队列…",
        },
        CompareExecuteCount => "compare.execute_count" (fn compare_execute_count(count, bytes)) {
            en: "Execute Sync ({count} · {bytes})",
            zh_cn: "执行同步（{count} 项 · {bytes}）",
        },
        CompareSummaryUploads => "compare.summary.uploads" (fn compare_summary_uploads(count, bytes)) {
            en: "Upload {count} ({bytes})",
            zh_cn: "上传 {count}（{bytes}）",
        },
        CompareSummaryDownloads => "compare.summary.downloads" (fn compare_summary_downloads(count, bytes)) {
            en: "Download {count} ({bytes})",
            zh_cn: "下载 {count}（{bytes}）",
        },
        CompareSummaryConflicts => "compare.summary.conflicts" (fn compare_summary_conflicts(count)) {
            en: "{count} conflicts",
            zh_cn: "{count} 项冲突",
        },
        CompareSummarySkipped => "compare.summary.skipped" (fn compare_summary_skipped(count)) {
            en: "{count} skipped",
            zh_cn: "跳过 {count} 项",
        },
        CompareHashFallback => "compare.hash_fallback" (fn compare_hash_fallback(reason)) {
            en: "Remote SHA-256 unavailable ({reason}); fell back to size + mtime.",
            zh_cn: "远程 SHA-256 不可用（{reason}），已回退为大小 + 时间对比。",
        },
        CompareStatusOnlyLocal => "compare.status.only_local" {
            en: "Only Local",
            zh_cn: "仅本地",
        },
        CompareStatusOnlyRemote => "compare.status.only_remote" {
            en: "Only Remote",
            zh_cn: "仅远程",
        },
        CompareStatusLocalNewer => "compare.status.local_newer" {
            en: "Local Newer",
            zh_cn: "本地较新",
        },
        CompareStatusRemoteNewer => "compare.status.remote_newer" {
            en: "Remote Newer",
            zh_cn: "远程较新",
        },
        CompareStatusDifferent => "compare.status.different" {
            en: "Different",
            zh_cn: "内容不同",
        },
        CompareStatusIdentical => "compare.status.identical" {
            en: "Identical",
            zh_cn: "一致",
        },
        CompareStatusConflict => "compare.status.conflict" {
            en: "Conflict",
            zh_cn: "冲突",
        },
        CompareActionUpload => "compare.action.upload" {
            en: "Upload →",
            zh_cn: "上传 →",
        },
        CompareActionDownload => "compare.action.download" {
            en: "← Download",
            zh_cn: "← 下载",
        },
        CompareActionSkip => "compare.action.skip" {
            en: "Skip",
            zh_cn: "跳过",
        },
        CompareActionConflict => "compare.action.conflict" {
            en: "Choose",
            zh_cn: "需选择",
        },
        NoticeCompareQueued => "notice.compare_queued" (fn notice_compare_queued(count)) {
            en: "Queued {count} sync transfers",
            zh_cn: "已加入 {count} 项同步传输任务",
        },
        // P4.2: Symlink, Chown, Server-Side Copy, Server-Side Archive & Extract
        ActionCreateSymlink => "action.create_symlink" {
            en: "Symlink",
            zh_cn: "创建软链",
        },
        ActionChown => "action.chown" {
            en: "Chown",
            zh_cn: "修改所有者",
        },
        ActionCopyRemote => "action.copy_remote" {
            en: "Copy",
            zh_cn: "服务端复制",
        },
        ActionCompress => "action.compress" {
            en: "Archive",
            zh_cn: "压缩归档",
        },
        ActionExtract => "action.extract" {
            en: "Extract",
            zh_cn: "解压",
        },
        DialogSymlinkTitle => "dialog.symlink.title" {
            en: "Create Symbolic Link",
            zh_cn: "创建符号链接",
        },
        DialogSymlinkLinkLabel => "dialog.symlink.link_label" {
            en: "Link Name (or Absolute Path)",
            zh_cn: "链接名称（或绝对路径）",
        },
        DialogSymlinkLinkPlaceholder => "dialog.symlink.link_placeholder" {
            en: "e.g. current or /var/www/current",
            zh_cn: "例如 current 或 /var/www/current",
        },
        DialogSymlinkTargetLabel => "dialog.symlink.target_label" {
            en: "Target Path",
            zh_cn: "目标路径",
        },
        DialogSymlinkTargetPlaceholder => "dialog.symlink.target_placeholder" {
            en: "e.g. /var/www/release-1.0",
            zh_cn: "例如 /var/www/release-1.0",
        },
        DialogChownTitle => "dialog.chown.title" {
            en: "Change Owner (UID / GID)",
            zh_cn: "修改所有者（UID / GID）",
        },
        DialogChownUidLabel => "dialog.chown.uid_label" {
            en: "Owner UID",
            zh_cn: "所有者 UID",
        },
        DialogChownGidLabel => "dialog.chown.gid_label" {
            en: "Group GID",
            zh_cn: "所属组 GID",
        },
        DialogCopyTitle => "dialog.copy.title" {
            en: "Server-Side Copy",
            zh_cn: "服务端复制",
        },
        DialogCopyDstLabel => "dialog.copy.dst_label" {
            en: "Destination Remote Path",
            zh_cn: "远程目标路径",
        },
        DialogCopyDstPlaceholder => "dialog.copy.dst_placeholder" {
            en: "/path/to/copy",
            zh_cn: "/path/to/copy",
        },
        DialogArchiveTitle => "dialog.archive.title" {
            en: "Compress on Server",
            zh_cn: "服务端压缩归档",
        },
        DialogArchiveFormatLabel => "dialog.archive.format_label" {
            en: "Archive Format",
            zh_cn: "归档格式",
        },
        DialogArchiveNameLabel => "dialog.archive.name_label" {
            en: "Archive Filename",
            zh_cn: "归档文件名",
        },
        DialogArchiveNamePlaceholder => "dialog.archive.name_placeholder" {
            en: "backup.tar.gz",
            zh_cn: "backup.tar.gz",
        },
        DialogExtractTitle => "dialog.extract.title" {
            en: "Extract Archive on Server",
            zh_cn: "服务端解压归档",
        },
        DialogExtractDestLabel => "dialog.extract.dest_label" {
            en: "Extract Destination Directory",
            zh_cn: "解压目标目录",
        },
        ErrorInvalidUidGid => "error.invalid_uid_gid" {
            en: "UID and GID must be valid non-negative integers",
            zh_cn: "UID 和 GID 必须为有效的非负整数",
        },
        ErrorNotConnected => "error.not_connected" {
            en: "Not connected to an SFTP server",
            zh_cn: "未连接到 SFTP 服务器",
        },
        ErrorSymlinkFieldsRequired => "error.symlink_fields_required" {
            en: "Symlink name and target path are required",
            zh_cn: "请填写软链接名称和目标路径",
        },
        ErrorCopyDestRequired => "error.copy_dest_required" {
            en: "Destination path cannot be empty",
            zh_cn: "目标路径不能为空",
        },
        ErrorArchiveNameRequired => "error.archive_name_required" {
            en: "Archive name cannot be empty",
            zh_cn: "归档文件名不能为空",
        },
        ErrorExtractDestRequired => "error.extract_dest_required" {
            en: "Destination directory cannot be empty",
            zh_cn: "解压目标目录不能为空",
        },
        NoticeSymlinkCreated => "notice.symlink_created" (fn notice_symlink_created(link, target)) {
            en: "Created symlink {link} → {target}",
            zh_cn: "已创建软链接 {link} → {target}",
        },
        NoticeChown => "notice.chown" (fn notice_chown(name, uid, gid)) {
            en: "Updated owner of {name} to {uid}:{gid}",
            zh_cn: "已将 {name} 的所有者更新为 {uid}:{gid}",
        },
        NoticeCopied => "notice.copied" (fn notice_copied(dst, method)) {
            en: "Copied to {dst} ({method})",
            zh_cn: "已复制到 {dst}（{method}）",
        },
        NoticeArchived => "notice.archived" (fn notice_archived(path)) {
            en: "Created archive {path}",
            zh_cn: "已创建归档 {path}",
        },
        NoticeExtracted => "notice.extracted" (fn notice_extracted(dest)) {
            en: "Extracted archive into {dest}",
            zh_cn: "已解压归档至 {dest}",
        },
    }
}

pawsh_core::define_catalog! {
    /// Compile-time typed command-palette translation keys for `pawsh.sftp` (`cmd.*` namespace).
    pub catalog SftpCmdKey (namespace = "cmd") {
        ToggleDrawerTitle => "sftp.toggle_drawer.title" {
            en: "Toggle SFTP Drawer",
            zh_cn: "切换 SFTP 侧边栏",
        },
        ToggleDrawerDesc => "sftp.toggle_drawer.desc" {
            en: "Show or hide the SFTP drawer for the active SSH session",
            zh_cn: "显示或隐藏绑定当前 SSH 会话的 SFTP 侧边栏",
        },
        OpenTabTitle => "sftp.open_tab.title" {
            en: "Open SFTP Tab",
            zh_cn: "打开 SFTP 标签页",
        },
        OpenTabDesc => "sftp.open_tab.desc" {
            en: "Open a dual-pane SFTP file manager tab",
            zh_cn: "打开双栏 SFTP 文件管理器标签页",
        },
        OpenWindowTitle => "sftp.open_window.title" {
            en: "Open Standalone SFTP Window",
            zh_cn: "打开独立 SFTP 窗口",
        },
        OpenWindowDesc => "sftp.open_window.desc" {
            en: "Open an independent SFTP file transfer window",
            zh_cn: "在独立窗口中打开 SFTP 文件传输管理器",
        },
        CategorySftp => "category.sftp" {
            en: "SFTP",
            zh_cn: "SFTP",
        },
    }
}

pub const SFTP_BUNDLE_EN: TranslationBundle = SftpKey::BUNDLE_EN;
pub const SFTP_BUNDLE_ZH_CN: TranslationBundle = SftpKey::BUNDLE_ZH_CN;
pub const SFTP_CMD_BUNDLE_EN: TranslationBundle = SftpCmdKey::BUNDLE_EN;
pub const SFTP_CMD_BUNDLE_ZH_CN: TranslationBundle = SftpCmdKey::BUNDLE_ZH_CN;

pub const SFTP_BUNDLES: &[TranslationBundle] = &[
    SFTP_BUNDLE_EN,
    SFTP_BUNDLE_ZH_CN,
    SFTP_CMD_BUNDLE_EN,
    SFTP_CMD_BUNDLE_ZH_CN,
];

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::Locale;

    #[test]
    fn sftp_catalogs_are_valid_and_use_canonical_lowercase_category() {
        pawsh_core::assert_catalog_valid!(SftpKey);
        pawsh_core::assert_catalog_valid!(SftpCmdKey);

        assert_eq!(SftpCmdKey::CategorySftp.key(), "cmd.category.sftp");
        assert_eq!(
            SftpKey::rsearch_stats(1usize, 1usize, 1usize).format_static(Locale::En),
            "1 match · 1 dir · 1 file"
        );
        assert_eq!(
            SftpKey::rsearch_stats(3usize, 2usize, 10usize).format_static(Locale::En),
            "3 matches · 2 dirs · 10 files"
        );
        assert_eq!(
            SftpKey::rsearch_stats(3usize, 2usize, 10usize).format_static(Locale::ZhCn),
            "3 项匹配 · 2 个目录 · 10 个文件"
        );
    }
}
