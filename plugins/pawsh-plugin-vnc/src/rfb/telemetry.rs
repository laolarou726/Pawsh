//! Lightweight rolling-window VNC session telemetry accumulator updating `DesktopTelemetry`.

use pawsh_core::{DesktopCapabilities, DesktopTelemetry};
use std::time::Instant;

/// Rolling-window telemetry tracker updated on the VNC worker thread (zero allocations).
#[derive(Debug)]
pub struct VncTelemetryTracker {
    window_start: Instant,
    frames_in_window: u32,
    rx_bytes_in_window: u64,
    tx_bytes_in_window: u64,
    ema_fps: f32,
    ema_decode_ms: f32,
    rx_kbps: f32,
    tx_kbps: f32,
    rtt_ms: Option<u32>,
    total_frames: u64,
    last_rect_count: u32,
    framebuffer_width: u32,
    framebuffer_height: u32,
    active_encoding: &'static str,
    security_label: &'static str,
    encrypted: bool,
    color_depth_bits: u8,
    capabilities: DesktopCapabilities,
}

impl Default for VncTelemetryTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl VncTelemetryTracker {
    pub fn new() -> Self {
        Self {
            window_start: Instant::now(),
            frames_in_window: 0,
            rx_bytes_in_window: 0,
            tx_bytes_in_window: 0,
            ema_fps: 0.0,
            ema_decode_ms: 0.0,
            rx_kbps: 0.0,
            tx_kbps: 0.0,
            rtt_ms: None,
            total_frames: 0,
            last_rect_count: 0,
            framebuffer_width: 0,
            framebuffer_height: 0,
            active_encoding: "Auto",
            security_label: "None",
            encrypted: false,
            color_depth_bits: 32,
            capabilities: DesktopCapabilities::empty(),
        }
    }

    pub fn set_connection_meta(
        &mut self,
        security_label: &'static str,
        encrypted: bool,
        color_depth_bits: u8,
        capabilities: DesktopCapabilities,
    ) {
        self.security_label = security_label;
        self.encrypted = encrypted;
        self.color_depth_bits = color_depth_bits;
        self.capabilities = capabilities;
    }

    pub fn set_dimensions(&mut self, width: u32, height: u32) {
        self.framebuffer_width = width;
        self.framebuffer_height = height;
    }

    pub fn set_color_depth(&mut self, bits: u8) {
        self.color_depth_bits = bits;
    }

    pub fn set_capabilities(&mut self, capabilities: DesktopCapabilities) {
        self.capabilities = capabilities;
    }

    pub fn record_tx_bytes(&mut self, bytes: u64) {
        self.tx_bytes_in_window = self.tx_bytes_in_window.saturating_add(bytes);
    }

    pub fn record_rtt_ms(&mut self, rtt_ms: u32) {
        self.rtt_ms = Some(rtt_ms);
    }

    /// Records one completed `FramebufferUpdate` and returns `true` when the rolling snapshot
    /// should be published to `DesktopFramebuffer::update_telemetry`.
    pub fn record_frame(
        &mut self,
        rects: u32,
        rx_bytes: u64,
        decode_ms: f32,
        dominant_encoding: &'static str,
    ) -> bool {
        self.total_frames = self.total_frames.saturating_add(1);
        self.frames_in_window = self.frames_in_window.saturating_add(1);
        self.rx_bytes_in_window = self.rx_bytes_in_window.saturating_add(rx_bytes);
        self.last_rect_count = rects;
        self.active_encoding = dominant_encoding;

        if self.total_frames == 1 {
            self.ema_decode_ms = decode_ms;
        } else {
            self.ema_decode_ms = self.ema_decode_ms * 0.8 + decode_ms * 0.2;
        }

        let elapsed = self.window_start.elapsed().as_secs_f32();
        if elapsed >= 0.5 {
            let inst_fps = (self.frames_in_window as f32) / elapsed;
            self.ema_fps = if self.ema_fps == 0.0 {
                inst_fps
            } else {
                self.ema_fps * 0.5 + inst_fps * 0.5
            };
            self.rx_kbps = ((self.rx_bytes_in_window as f32) * 8.0 / 1000.0) / elapsed;
            self.tx_kbps = ((self.tx_bytes_in_window as f32) * 8.0 / 1000.0) / elapsed;
            self.frames_in_window = 0;
            self.rx_bytes_in_window = 0;
            self.tx_bytes_in_window = 0;
            self.window_start = Instant::now();
            return true;
        }
        self.total_frames <= 3
    }

    /// Produces a snapshot suitable for `DesktopFramebuffer::update_telemetry`.
    pub fn snapshot(&self) -> DesktopTelemetry {
        DesktopTelemetry {
            fps: self.ema_fps,
            rtt_ms: self.rtt_ms,
            decode_ms: self.ema_decode_ms,
            rx_kbps: self.rx_kbps,
            tx_kbps: self.tx_kbps,
            frames_received: self.total_frames,
            rects_last_frame: self.last_rect_count,
            framebuffer_width: self.framebuffer_width,
            framebuffer_height: self.framebuffer_height,
            active_encoding: self.active_encoding.to_string(),
            security_label: self.security_label.to_string(),
            encrypted: self.encrypted,
            color_depth_bits: self.color_depth_bits,
            capabilities: self.capabilities,
        }
    }
}
