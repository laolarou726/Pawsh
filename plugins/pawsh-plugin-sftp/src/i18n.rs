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
            en: "Reopening SFTP channel…",
            zh_cn: "正在重连 SFTP 通道…",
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
            en: "Hidden: On",
            zh_cn: "隐藏文件：显示",
        },
        ActionHiddenHide => "action.hidden_hide" {
            en: "Hidden: Off",
            zh_cn: "隐藏文件：隐藏",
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
            en: "Follow Terminal CWD: On",
            zh_cn: "跟随终端目录：开",
        },
        ActionFollowCwdOff => "action.follow_cwd_off" {
            en: "Follow Terminal CWD: Off",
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
            zh_cn: "上传路径…",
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
            zh_cn: "预览/编辑",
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
            en: "Editor command (e.g. code --wait, empty = OS default)…",
            zh_cn: "外部编辑器命令（如 code --wait，留空使用系统默认）…",
        },
        PlaceholderRemoteSearchName => "placeholder.remote_search_name" {
            en: "Filename pattern (e.g. *.conf, nginx)…",
            zh_cn: "文件名模式（如 *.conf、nginx）…",
        },
        PlaceholderRemoteSearchContent => "placeholder.remote_search_content" {
            en: "Content grep pattern (optional)…",
            zh_cn: "文件内容关键词/正则（可选）…",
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
            en: "Saved / SSH Config Hosts",
            zh_cn: "已保存 / SSH 配置主机",
        },
        LiveSessions => "live_sessions" {
            en: "Active SSH Sessions",
            zh_cn: "活动 SSH 会话",
        },
        EmptyNoSsh => "empty.no_ssh" {
            en: "Focus an active SSH session or connect standalone below.",
            zh_cn: "请聚焦活动 SSH 会话，或在下方建立独立连接。",
        },
        EmptyStandalone => "empty.standalone" {
            en: "Enter user@host[:port] or pick a saved SSH host to browse files.",
            zh_cn: "输入 user@host[:port] 或选择已保存主机以浏览远程文件。",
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
            en: "SFTP channel reopened after reconnect",
            zh_cn: "SSH 重连后已自动恢复 SFTP 通道",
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
            en: "Opened {name} in external editor (auto-upload active)",
            zh_cn: "已在外部编辑器打开 {name}（自动上传已启用）",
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
            en: "Closed external edit session for {name}",
            zh_cn: "已关闭 {name} 的外部编辑会话",
        },
        NoticePreviewSaved => "notice.preview_saved" (fn notice_preview_saved(name)) {
            en: "Saved changes to {name}",
            zh_cn: "已保存 {name} 到远程服务器",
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
            en: "Recursive Remote Search",
            zh_cn: "递归远程搜索",
        },
        TooltipCancelTransfer => "tooltip.cancel_transfer" {
            en: "Cancel Transfer",
            zh_cn: "取消传输",
        },
        TooltipResumeTransfer => "tooltip.resume_transfer" {
            en: "Resume Transfer",
            zh_cn: "继续断点续传",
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
            en: "Default Transfer Conflict Policy",
            zh_cn: "默认传输冲突处理策略",
        },
        // Transfer Conflict Modal
        ConflictTitle => "conflict.title" {
            en: "File Transfer Conflict",
            zh_cn: "文件传输冲突",
        },
        ConflictSubtitleUpload => "conflict.subtitle_upload" {
            en: "Remote file already exists at destination",
            zh_cn: "远程目标位置已存在同名文件",
        },
        ConflictSubtitleDownload => "conflict.subtitle_download" {
            en: "Local file already exists at destination",
            zh_cn: "本地目标位置已存在同名文件",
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
            en: "Binary file cannot be edited inline. Download or open in an external editor.",
            zh_cn: "二进制文件无法在线编辑，请下载到本地或使用外部编辑器打开。",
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
            en: "Grep",
            zh_cn: "内容搜索",
        },
        RsearchScanning => "rsearch.scanning" {
            en: "Searching remote directories…",
            zh_cn: "正在搜索远程目录…",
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
            en: "Drop here to download to {dir}",
            zh_cn: "拖拽到此处下载到 {dir}",
        },
        DragBadge => "drag.badge" (fn drag_badge(name)) {
            en: "Drag to local folder · {name}",
            zh_cn: "拖拽到本地文件夹 · {name}",
        },
        DragDrawerZone => "drag.drawer_zone" {
            en: "Drop remote item here to download",
            zh_cn: "拖放远程文件到此处即可下载",
        },
    }
}

pawsh_core::define_catalog! {
    /// Compile-time typed command-palette translation keys for `pawsh.sftp` (`cmd.*` namespace).
    pub catalog SftpCmdKey (namespace = "cmd") {
        ToggleDrawerTitle => "sftp.toggle_drawer.title" {
            en: "Toggle SFTP Drawer (Bound)",
            zh_cn: "切换 SFTP 侧边面板（绑定会话）",
        },
        ToggleDrawerDesc => "sftp.toggle_drawer.desc" {
            en: "Show or hide the right-docked SFTP browser bound to the active SSH session",
            zh_cn: "显示或隐藏停靠在右侧并绑定当前 SSH 会话的 SFTP 文件浏览器",
        },
        OpenTabTitle => "sftp.open_tab.title" {
            en: "Open SFTP Tab",
            zh_cn: "打开 SFTP 标签页",
        },
        OpenTabDesc => "sftp.open_tab.desc" {
            en: "Open a dual-pane SFTP file manager tab (bound or standalone)",
            zh_cn: "以双栏标签页打开 SFTP 文件管理器（支持绑定或独立连接）",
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
