//! Compile-time verified English (`en`) and Simplified Chinese (`zh-CN`) translation catalog
//! for Pawsh's built-in Graphical Remote Desktop pane (`DesktopPaneView` toolbar, live settings
//! drawer, special keys menu, and connection status overlays).

pawsh_core::define_catalog! {
    /// Typed Graphical Remote Desktop pane translation keys under namespace `"desktop"`.
    pub catalog DesktopKey (namespace = "desktop", catalog = "desktop") {
        // Toolbar & status
        StatusConnecting => "status.connecting",
        StatusAuthenticating => "status.authenticating",
        StatusConnected => "status.connected",
        StatusReconnecting => "status.reconnecting" (fn status_reconnecting(attempt)),
        StatusDisconnected => "status.disconnected",
        StatusFailed => "status.failed",
        WaitingFirstFrame => "status.waiting_frame",

        // Toolbar buttons & tooltips
        ToolbarScaleFit => "toolbar.scale.fit",
        ToolbarScaleActual => "toolbar.scale.actual",
        ToolbarScaleStretch => "toolbar.scale.stretch",
        ToolbarViewOnly => "toolbar.view_only",
        ToolbarCaptureKeys => "toolbar.capture_keys",
        ToolbarCaptureActiveHint => "toolbar.capture_hint",
        ToolbarSpecialKeys => "toolbar.special_keys",
        ToolbarClipboardSend => "toolbar.clipboard_send",
        ToolbarClipboardType => "toolbar.clipboard_type",
        ToolbarRefresh => "toolbar.refresh",
        ToolbarReconnect => "toolbar.reconnect",
        ToolbarLiveSettings => "toolbar.live_settings",
        ToolbarCollapse => "toolbar.collapse",
        ToolbarExpand => "toolbar.expand",

        // Live settings drawer
        DrawerTitle => "drawer.title",
        DrawerSubtitle => "drawer.subtitle",
        SectionDisplay => "drawer.section.display",
        SectionPerformance => "drawer.section.performance",
        SectionInput => "drawer.section.input",
        SectionSpecialKeys => "drawer.section.special_keys",
        SectionProtocol => "drawer.section.protocol",
        LabelScalingMode => "drawer.scaling_mode",
        LabelDynamicResize => "drawer.dynamic_resize",
        LabelDynamicResizeDesc => "drawer.dynamic_resize_desc",
        LabelCursorMode => "drawer.cursor_mode",
        CursorLocal => "drawer.cursor.local",
        CursorRemote => "drawer.cursor.remote",
        CursorDot => "drawer.cursor.dot",
        LabelTargetFps => "drawer.target_fps",
        FpsUnlimited => "drawer.fps.unlimited",
        LabelQualityPreset => "drawer.quality_preset",
        QualityAuto => "drawer.quality.auto",
        QualityLossless => "drawer.quality.lossless",
        QualityHigh => "drawer.quality.high",
        QualityBalanced => "drawer.quality.balanced",
        QualityLow => "drawer.quality.low",
        LabelCompression => "drawer.compression",
        LabelJpegQuality => "drawer.jpeg_quality",
        LabelTelemetryHud => "drawer.telemetry_hud",
        LabelViewOnly => "drawer.view_only",
        LabelCaptureKeys => "drawer.capture_keys",
        LabelClipboard => "drawer.clipboard",
        ClipBidirectional => "drawer.clip.both",
        ClipSendOnly => "drawer.clip.send",
        ClipRecvOnly => "drawer.clip.recv",
        ClipOff => "drawer.clip.off",
        LabelScrollSpeed => "drawer.scroll_speed",
        EncryptedBadge => "drawer.encrypted",
        UnencryptedBadge => "drawer.unencrypted",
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
