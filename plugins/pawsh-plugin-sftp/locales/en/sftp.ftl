# Fluent translation catalog `SftpKey` (`sftp.*`) — English (`en`)
sftp-title = SFTP Files
sftp-drawer-title = SFTP Browser
sftp-mode-bound = Bound
sftp-mode-standalone = Standalone
sftp-status-disconnected = Disconnected
sftp-status-connecting = Connecting to { $host }…
sftp-status-connected = Connected · { $host }
sftp-status-reconnecting = Reconnecting…
sftp-status-error = Error: { $error }
sftp-action-connect = Connect
sftp-action-disconnect = Disconnect
sftp-action-refresh = Refresh
sftp-action-up = Up
sftp-action-home = Home
sftp-action-hidden_show = Show Hidden
sftp-action-hidden_hide = Hide Hidden
sftp-action-follow_on = Following Active SSH
sftp-action-follow_off = Locked to Session
sftp-action-follow_cwd_on = Follow Directory: On
sftp-action-follow_cwd_off = Follow Directory: Off
sftp-action-popout_window = Pop Out Window
sftp-action-open_tab = Open Tab
sftp-action-dock_drawer = Dock to SSH
sftp-action-upload = Upload →
sftp-action-download = ← Download
sftp-action-upload_path = Upload File…
sftp-action-new_folder = New Folder
sftp-action-rename = Rename
sftp-action-chmod = Chmod
sftp-action-delete = Delete
sftp-action-confirm_delete = Confirm Delete
sftp-action-cancel = Cancel
sftp-action-apply = Apply
sftp-action-clear_finished = Clear Finished
sftp-action-resume = Resume
sftp-action-preview = Preview
sftp-action-edit_external = External Editor
sftp-action-configure_editor = Editor
sftp-action-remote_search = Remote Search
sftp-action-pin_bookmark = Pin Folder
sftp-action-unpin_bookmark = Unpin Folder
sftp-action-stage_download = Save to Folder…
sftp-pane-local = Local Files
sftp-pane-remote = Remote SFTP
sftp-local-drives_title = Drives
sftp-local-drives_root = This PC (Drives)
sftp-col-name = Name
sftp-col-size = Size
sftp-col-perms = Permissions
sftp-col-modified = Modified
sftp-placeholder-quick_connect = user@host[:port]
sftp-placeholder-search = Filter files…
sftp-placeholder-new_folder = New folder name…
sftp-placeholder-rename = New name…
sftp-placeholder-chmod = Octal mode (e.g. 0755)…
sftp-placeholder-upload_path = Local file or folder path…
sftp-placeholder-local_path = Local path (e.g. D:\ or ~/projects)…
sftp-placeholder-remote_path = Remote path…
sftp-placeholder-external_editor = Editor command (e.g. code --wait)…
sftp-placeholder-remote_search_name = Filename pattern…
sftp-placeholder-remote_search_content = File content…
sftp-placeholder-bookmark_label = Bookmark label…
sftp-placeholder-stage_folder = Local destination folder path…
sftp-saved_hosts = Saved Hosts
sftp-live_sessions = Active SSH Sessions
sftp-empty-no_ssh = Select an SSH session or connect below.
sftp-empty-standalone = Connect to a host or pick one below.
sftp-empty-dir = Folder is empty
sftp-empty-no_matches = No matching entries
sftp-empty-no_drives = No local drives available
sftp-loading = Loading…
sftp-delete_prompt = Delete '{ $name }' permanently?
sftp-queue-title = Transfers
sftp-queue-active = { $count } active
sftp-queue-empty = No transfers yet
sftp-queue-queued = Queued
sftp-queue-completed = Done
sftp-queue-skipped = Skipped
sftp-queue-cancelled = Cancelled
sftp-queue-failed = Failed
sftp-queue-resumed_from = Resumed @ { $offset }
sftp-titlebar-tooltip = SFTP
sftp-notice-attached = Attached to SSH session
sftp-notice-reopened = SFTP reconnected
sftp-notice-uploaded = Uploaded { $name }
sftp-notice-downloaded = Downloaded { $name }
sftp-notice-skipped = Skipped { $name }
sftp-notice-mkdir = Created folder { $name }
sftp-notice-renamed = Renamed to { $name }
sftp-notice-deleted = Deleted { $name }
sftp-notice-chmod = Updated permissions to { $mode }
sftp-notice-followed_cwd = Followed terminal directory { $path }
sftp-notice-edit_opened = Opened { $name } in external editor
sftp-notice-edit_uploaded = Auto-uploaded changes to { $name }
sftp-notice-edit_conflict = { $name } changed on server. Force upload or close.
sftp-notice-edit_closed = Stopped watching { $name }
sftp-notice-preview_saved = Saved { $name }
sftp-notice-editor_updated = Updated external editor command
sftp-notice-bookmark_added = Pinned bookmark '{ $name }'
sftp-notice-bookmark_removed = Removed bookmark
sftp-notice-bookmark_renamed = Renamed bookmark to '{ $name }'
sftp-notice-drag_download_started = Downloading { $name } to { $dir }
sftp-tooltip-close = Close SFTP Drawer
sftp-tooltip-edit_path = Edit Remote Path
sftp-tooltip-search = Filter Files
sftp-tooltip-remote_search = Remote Search
sftp-tooltip-cancel_transfer = Cancel Transfer
sftp-tooltip-resume_transfer = Resume
sftp-tooltip-refresh_local = Refresh Local Files
sftp-tooltip-refresh_remote = Refresh Remote Files
sftp-tooltip-local_drives = Show All Drives
sftp-tooltip-switch_drive = Switch to { $drive }
sftp-tooltip-open_drive = Open Drive
sftp-tooltip-open_folder = Open Folder
sftp-tooltip-upload = Upload
sftp-tooltip-download = Download
sftp-tooltip-preview = Preview / Quick Edit
sftp-tooltip-edit_external = Open in External Editor
sftp-tooltip-rename_bookmark = Rename Bookmark
sftp-tooltip-remove_bookmark = Remove Bookmark
sftp-tooltip-conflict_policy = Conflict Policy

# Transfer Conflict Modal
sftp-conflict-title = File Transfer Conflict
sftp-conflict-subtitle_upload = Remote file already exists
sftp-conflict-subtitle_download = Local file already exists
sftp-conflict-source = Source
sftp-conflict-existing = Existing
sftp-conflict-apply_all = Apply to all remaining conflicts
sftp-conflict-overwrite = Overwrite
sftp-conflict-overwrite_newer = Overwrite if Newer
sftp-conflict-rename = Rename
sftp-conflict-skip = Skip
sftp-conflict-policy-ask = Conflict: Ask
sftp-conflict-policy-overwrite = Conflict: Overwrite
sftp-conflict-policy-overwrite_newer = Conflict: Newer
sftp-conflict-policy-rename = Conflict: Rename
sftp-conflict-policy-skip = Conflict: Skip

# Remote Edit Strip
sftp-edit-watching = Watching { $name }
sftp-edit-uploading = Uploading { $name }…
sftp-edit-synced = Synced { $name }
sftp-edit-conflict = Server Conflict · { $name }
sftp-edit-sync_now = Sync
sftp-edit-force_upload = Force Upload
sftp-edit-close_session = Done

# Preview & Quick-Edit Modal
sftp-preview-title = Preview · { $name }
sftp-preview-dirty = Unsaved changes
sftp-preview-clean = Saved
sftp-preview-edit_mode = Quick Edit
sftp-preview-read_mode = Read Only
sftp-preview-save = Save to Remote
sftp-preview-saving = Saving…
sftp-preview-revert = Revert
sftp-preview-close = Close
sftp-preview-binary_notice = Binary file — download or open externally.
sftp-preview-edit_hint = Type directly to edit · Ctrl/Cmd+S to save · Esc to close

# Remote Search Panel
sftp-rsearch-title = Remote Search
sftp-rsearch-run = Search
sftp-rsearch-stop = Stop
sftp-rsearch-mode-substring = Substring
sftp-rsearch-mode-glob = Glob
sftp-rsearch-mode-regex = Regex
sftp-rsearch-case_sensitive = Aa
sftp-rsearch-hidden = Hidden
sftp-rsearch-filename_btn = Name
sftp-rsearch-content_btn = Content
sftp-rsearch-scanning = Searching…
sftp-rsearch-stats =
    { $matches ->
        [one] { $matches } match
       *[other] { $matches } matches
    } · { $dirs ->
        [one] { $dirs } dir
       *[other] { $dirs } dirs
    } · { $files ->
        [one] { $files } file
       *[other] { $files } files
    }
sftp-rsearch-truncated = Truncated
sftp-rsearch-cancelled = Cancelled
sftp-rsearch-empty = No remote matches found
sftp-rsearch-jump = Jump

# Bookmarks & Drag-Out
sftp-bookmarks-title = Bookmarks
sftp-drag-hint = Drop to download to { $dir }
sftp-drag-badge = Drag to local folder · { $name }
sftp-drag-drawer_zone = Drop remote item here to download

# Errors & Timeouts
sftp-error-request_timeout = SFTP { $op } timed out after { $secs }s

# Preferences -> SFTP Settings Tab
sftp-settings-tab_label = SFTP
sftp-settings-section-connection = Connection & Timeouts
sftp-settings-section-behavior = Transfers & Behavior
sftp-settings-reset = Reset Defaults
sftp-settings-timeout-title = Request Timeout
sftp-settings-timeout-subtitle = Maximum wait time per SFTP request before failing instead of hanging (5–300s).
sftp-settings-timeout-value = { $secs } s
sftp-settings-timeout-decrease = Decrease timeout
sftp-settings-timeout-increase = Increase timeout
sftp-settings-conflict-title = Transfer Conflict Policy
sftp-settings-conflict-subtitle = Default behavior when a destination file already exists during upload or download.
sftp-settings-follow_ssh-title = Follow Active SSH Session
sftp-settings-follow_ssh-subtitle = Automatically bind the SFTP drawer to whichever SSH terminal tab is active.
sftp-settings-follow_cwd-title = Follow Terminal Directory
sftp-settings-follow_cwd-subtitle = Keep the bound SFTP file browser synchronized with your SSH shell working directory.
sftp-settings-show_hidden-title = Show Hidden Files
sftp-settings-show_hidden-subtitle = Display dotfiles and hidden directories in both local and remote panes.
sftp-settings-auto_upload-title = Auto-Upload External Edits
sftp-settings-auto_upload-subtitle = Automatically sync saved changes back to the remote server when editing remotely.

# P4.2: Parallel Transfers, ETA, Total Progress & History
sftp-settings-parallel-title = Max Parallel Transfers
sftp-settings-parallel-subtitle = Maximum number of files uploaded or downloaded simultaneously over a single SFTP session (1–8).
sftp-settings-parallel-value = { $count } concurrent
sftp-settings-parallel-decrease = Decrease parallel transfers
sftp-settings-parallel-increase = Increase parallel transfers
sftp-queue-tab-active = Queue
sftp-queue-tab-history = History
sftp-queue-eta = ETA { $eta }
sftp-queue-auto_resuming = Auto-resuming ({ $attempt }/{ $max })…
sftp-queue-total_summary = { $done_files }/{ $total_files } files · { $done_bytes } / { $total_bytes }
sftp-history-empty = No transfer history yet
sftp-history-clear = Clear History
sftp-history-retry = Retry Transfer

# P4.2: Folder Compare & 1-Way / 2-Way Sync
sftp-action-compare_sync = Compare & Sync
sftp-compare-title = Folder Compare & Sync (Dry-Run Preview)
sftp-compare-dir-upload = 1-Way Upload →
sftp-compare-dir-download = ← 1-Way Download
sftp-compare-dir-two_way = 2-Way Sync
sftp-compare-method-size_mtime = Size + Time (±2s)
sftp-compare-method-hash = SHA-256 Hash
sftp-compare-rescan = Compare
sftp-compare-scanning = Comparing local and remote directories…
sftp-compare-empty = Directories are empty or identical
sftp-compare-select_all = Select All
sftp-compare-select_none = Deselect All
sftp-compare-execute = Execute Sync
sftp-compare-executing = Queueing Sync…
sftp-compare-execute_count = Execute Sync ({ $count } · { $bytes })
sftp-compare-summary-uploads = Upload { $count } ({ $bytes })
sftp-compare-summary-downloads = Download { $count } ({ $bytes })
sftp-compare-summary-conflicts = { $count } conflicts
sftp-compare-summary-skipped = { $count } skipped
sftp-compare-hash_fallback = Remote SHA-256 unavailable ({ $reason }); fell back to size + mtime.
sftp-compare-status-only_local = Only Local
sftp-compare-status-only_remote = Only Remote
sftp-compare-status-local_newer = Local Newer
sftp-compare-status-remote_newer = Remote Newer
sftp-compare-status-different = Different
sftp-compare-status-identical = Identical
sftp-compare-status-conflict = Conflict
sftp-compare-action-upload = Upload →
sftp-compare-action-download = ← Download
sftp-compare-action-skip = Skip
sftp-compare-action-conflict = Choose
sftp-notice-compare_queued = Queued { $count } sync transfers

# P4.2: Symlink, Chown, Server-Side Copy, Server-Side Archive & Extract
sftp-action-create_symlink = Symlink
sftp-action-chown = Chown
sftp-action-copy_remote = Copy
sftp-action-compress = Archive
sftp-action-extract = Extract
sftp-dialog-symlink-title = Create Symbolic Link
sftp-dialog-symlink-link_label = Link Name (or Absolute Path)
sftp-dialog-symlink-link_placeholder = e.g. current or /var/www/current
sftp-dialog-symlink-target_label = Target Path
sftp-dialog-symlink-target_placeholder = e.g. /var/www/release-1.0
sftp-dialog-chown-title = Change Owner (UID / GID)
sftp-dialog-chown-uid_label = Owner UID
sftp-dialog-chown-gid_label = Group GID
sftp-dialog-copy-title = Server-Side Copy
sftp-dialog-copy-dst_label = Destination Remote Path
sftp-dialog-copy-dst_placeholder = /path/to/copy
sftp-dialog-archive-title = Compress on Server
sftp-dialog-archive-format_label = Archive Format
sftp-dialog-archive-name_label = Archive Filename
sftp-dialog-archive-name_placeholder = backup.tar.gz
sftp-dialog-extract-title = Extract Archive on Server
sftp-dialog-extract-dest_label = Extract Destination Directory
sftp-error-invalid_uid_gid = UID and GID must be valid non-negative integers
sftp-error-not_connected = Not connected to an SFTP server
sftp-error-select_local_folder = Select a local drive or folder first
sftp-error-symlink_fields_required = Symlink name and target path are required
sftp-error-copy_dest_required = Destination path cannot be empty
sftp-error-archive_name_required = Archive name cannot be empty
sftp-error-extract_dest_required = Destination directory cannot be empty
sftp-notice-symlink_created = Created symlink { $link } → { $target }
sftp-notice-chown = Updated owner of { $name } to { $uid }:{ $gid }
sftp-notice-copied = Copied to { $dst } ({ $method })
sftp-notice-archived = Created archive { $path }
sftp-notice-extracted = Extracted archive into { $dest }

# Multi-Selection & Batch Operations
sftp-selection-count = { $count } selected
sftp-action-select_all = Select All
sftp-action-clear_selection = Clear Selection
sftp-action-delete_count = Delete ({ $count })
sftp-action-download_count = Download ({ $count })
sftp-action-upload_count = Upload ({ $count })
sftp-delete-modal-title_single = Delete Item
sftp-delete-modal-title_batch = Delete { $count } Items
sftp-delete-batch_prompt = Permanently delete { $count } selected items?
sftp-delete-dir_recursive_note = Selected folders and all of their contents will be permanently deleted.
sftp-delete-more_items = +{ $count } more
sftp-notice-deleted_batch = Deleted { $count } items
sftp-notice-delete_partial = Deleted { $deleted }, failed { $failed }: { $detail }
sftp-error-delete_batch_failed = Failed to delete { $failed } items: { $detail }
