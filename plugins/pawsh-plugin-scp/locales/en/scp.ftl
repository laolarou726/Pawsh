# Fluent translation catalog `ScpKey` (`scp.*`) — English (`en`)
scp-tab-title = Drag & Drop Transfer
scp-overlay-drop_title =
    Drop { $count ->
        [one] { $count } item
       *[other] { $count } items
    } to upload
scp-overlay-drop_single = Drop to upload
scp-overlay-target_host = { $host }
scp-overlay-target_dir = { $dir }
scp-toast-uploading = Uploading ({ $done }/{ $total })
scp-toast-completed =
    Uploaded { $count ->
        [one] { $count } file
       *[other] { $count } files
    }
scp-toast-completed_dirs =
    Created { $count ->
        [one] { $count } folder
       *[other] { $count } folders
    }
scp-toast-cancelled = Upload cancelled
scp-toast-failed = Upload failed: { $error }
scp-toast-cancel = Cancel
scp-toast-dismiss = Dismiss
scp-status-uploading = Upload ↑ { $pct }% ({ $done }/{ $total })
scp-settings-section-general = Drag & Drop Upload
scp-settings-enabled-title = Enable Drag & Drop Upload
scp-settings-status_bar-title = Show Status Bar Progress
scp-settings-fallback_dir-title = Default Remote Directory
scp-settings-fallback_dir-subtitle = Used when remote directory is unknown.
scp-settings-fallback_dir-edit = Edit Path
scp-settings-fallback_dir-apply = Save
scp-settings-fallback_dir-cancel = Cancel
scp-settings-section-history = Recent Transfers
scp-settings-history-empty = No recent uploads
scp-settings-history-clear = Clear Log
scp-settings-badge-sftp = Done
scp-settings-badge-running = Running
scp-settings-badge-cancelled = Cancelled
scp-settings-badge-failed = Failed
