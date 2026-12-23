//! Compile-time verified English (`en`) and Simplified Chinese (`zh-CN`) translation catalog
//! for Pawsh's built-in Graphical Remote Desktop pane (`DesktopPaneView` toolbar, live settings
//! drawer, special keys menu, and connection status overlays).

pawsh_core::define_catalog! {
    /// Typed Graphical Remote Desktop pane translation keys under namespace `"desktop"`.
    pub catalog DesktopKey (namespace = "desktop") {
        // Toolbar & status
        StatusConnecting => "status.connecting" {
            en: "Connecting…",
            zh_cn: "正在连接…",
        },
        StatusAuthenticating => "status.authenticating" {
            en: "Authenticating…",
            zh_cn: "正在验证身份…",
        },
        StatusConnected => "status.connected" {
            en: "Connected",
            zh_cn: "已连接",
        },
        StatusReconnecting => "status.reconnecting" (fn status_reconnecting(attempt)) {
            en: "Reconnecting (attempt {attempt})…",
            zh_cn: "正在重连（第 {attempt} 次）…",
        },
        StatusDisconnected => "status.disconnected" {
            en: "Disconnected",
            zh_cn: "已断开连接",
        },
        StatusFailed => "status.failed" {
            en: "Connection Failed",
            zh_cn: "连接失败",
        },
        WaitingFirstFrame => "status.waiting_frame" {
            en: "Waiting for remote display…",
            zh_cn: "等待远程画面…",
        },

        // Toolbar buttons & tooltips
        ToolbarScaleFit => "toolbar.scale.fit" {
            en: "Fit",
            zh_cn: "适应",
        },
        ToolbarScaleActual => "toolbar.scale.actual" {
            en: "1:1",
            zh_cn: "1:1",
        },
        ToolbarScaleStretch => "toolbar.scale.stretch" {
            en: "Stretch",
            zh_cn: "拉伸",
        },
        ToolbarViewOnly => "toolbar.view_only" {
            en: "View Only",
            zh_cn: "只读模式",
        },
        ToolbarCaptureKeys => "toolbar.capture_keys" {
            en: "Capture Keys",
            zh_cn: "捕获快捷键",
        },
        ToolbarCaptureActiveHint => "toolbar.capture_hint" {
            en: "Keyboard captured",
            zh_cn: "已捕获键盘",
        },
        ToolbarSpecialKeys => "toolbar.special_keys" {
            en: "Keys",
            zh_cn: "组合键",
        },
        ToolbarClipboardSend => "toolbar.clipboard_send" {
            en: "Send Clipboard",
            zh_cn: "发送剪贴板",
        },
        ToolbarClipboardType => "toolbar.clipboard_type" {
            en: "Type Clipboard",
            zh_cn: "模拟键入剪贴板",
        },
        ToolbarRefresh => "toolbar.refresh" {
            en: "Force Full Refresh",
            zh_cn: "强制刷新整屏",
        },
        ToolbarReconnect => "toolbar.reconnect" {
            en: "Reconnect",
            zh_cn: "重新连接",
        },
        ToolbarLiveSettings => "toolbar.live_settings" {
            en: "Live Settings",
            zh_cn: "实时设置",
        },
        ToolbarCollapse => "toolbar.collapse" {
            en: "Hide Toolbar",
            zh_cn: "隐藏工具栏",
        },
        ToolbarExpand => "toolbar.expand" {
            en: "Show Toolbar",
            zh_cn: "显示工具栏",
        },

        // Live settings drawer
        DrawerTitle => "drawer.title" {
            en: "Session Live Settings",
            zh_cn: "会话实时设置",
        },
        DrawerSubtitle => "drawer.subtitle" {
            en: "Changes apply immediately without reconnecting",
            zh_cn: "更改立即生效，无需重新连接",
        },
        SectionDisplay => "drawer.section.display" {
            en: "Display & Scaling",
            zh_cn: "显示与缩放",
        },
        SectionPerformance => "drawer.section.performance" {
            en: "Performance & Quality",
            zh_cn: "性能与画质",
        },
        SectionInput => "drawer.section.input" {
            en: "Input & Clipboard",
            zh_cn: "输入与剪贴板",
        },
        SectionSpecialKeys => "drawer.section.special_keys" {
            en: "Special Key Combos",
            zh_cn: "特殊组合键",
        },
        SectionProtocol => "drawer.section.protocol" {
            en: "Protocol Options",
            zh_cn: "协议选项",
        },
        LabelScalingMode => "drawer.scaling_mode" {
            en: "Scaling Mode",
            zh_cn: "缩放模式",
        },
        LabelDynamicResize => "drawer.dynamic_resize" {
            en: "Dynamic Resolution",
            zh_cn: "动态调整分辨率",
        },
        LabelDynamicResizeDesc => "drawer.dynamic_resize_desc" {
            en: "Resize remote desktop when pane size changes",
            zh_cn: "窗格大小变化时自动调整远程分辨率",
        },
        LabelCursorMode => "drawer.cursor_mode" {
            en: "Cursor Mode",
            zh_cn: "光标模式",
        },
        CursorLocal => "drawer.cursor.local" {
            en: "Local",
            zh_cn: "本地",
        },
        CursorRemote => "drawer.cursor.remote" {
            en: "Remote",
            zh_cn: "远程",
        },
        CursorDot => "drawer.cursor.dot" {
            en: "Dot",
            zh_cn: "圆点",
        },
        LabelTargetFps => "drawer.target_fps" {
            en: "FPS Limit",
            zh_cn: "帧率上限",
        },
        FpsUnlimited => "drawer.fps.unlimited" {
            en: "Max",
            zh_cn: "不限",
        },
        LabelQualityPreset => "drawer.quality_preset" {
            en: "Quality Preset",
            zh_cn: "画质预设",
        },
        QualityAuto => "drawer.quality.auto" {
            en: "Auto",
            zh_cn: "自动",
        },
        QualityLossless => "drawer.quality.lossless" {
            en: "Lossless",
            zh_cn: "无损",
        },
        QualityHigh => "drawer.quality.high" {
            en: "High",
            zh_cn: "高",
        },
        QualityBalanced => "drawer.quality.balanced" {
            en: "Balanced",
            zh_cn: "均衡",
        },
        QualityLow => "drawer.quality.low" {
            en: "Low BW",
            zh_cn: "省流量",
        },
        LabelCompression => "drawer.compression" {
            en: "Compression Level",
            zh_cn: "压缩级别",
        },
        LabelJpegQuality => "drawer.jpeg_quality" {
            en: "JPEG Quality",
            zh_cn: "JPEG 画质",
        },
        LabelTelemetryHud => "drawer.telemetry_hud" {
            en: "Show Telemetry HUD",
            zh_cn: "显示性能遥测",
        },
        LabelViewOnly => "drawer.view_only" {
            en: "View-Only Mode",
            zh_cn: "只读观察模式",
        },
        LabelCaptureKeys => "drawer.capture_keys" {
            en: "Capture All Shortcuts",
            zh_cn: "捕获全部快捷键",
        },
        LabelClipboard => "drawer.clipboard" {
            en: "Clipboard Sync",
            zh_cn: "剪贴板同步",
        },
        ClipBidirectional => "drawer.clip.both" {
            en: "Both",
            zh_cn: "双向",
        },
        ClipSendOnly => "drawer.clip.send" {
            en: "Send",
            zh_cn: "仅发送",
        },
        ClipRecvOnly => "drawer.clip.recv" {
            en: "Recv",
            zh_cn: "仅接收",
        },
        ClipOff => "drawer.clip.off" {
            en: "Off",
            zh_cn: "关闭",
        },
        LabelScrollSpeed => "drawer.scroll_speed" {
            en: "Scroll Speed",
            zh_cn: "滚轮速度",
        },
        EncryptedBadge => "drawer.encrypted" {
            en: "Encrypted",
            zh_cn: "已加密",
        },
        UnencryptedBadge => "drawer.unencrypted" {
            en: "Unencrypted",
            zh_cn: "未加密",
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_catalog_is_valid() {
        pawsh_core::assert_catalog_valid!(DesktopKey);
    }
}
