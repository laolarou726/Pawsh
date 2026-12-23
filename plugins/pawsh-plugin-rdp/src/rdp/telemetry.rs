//! Rolling live telemetry tracker (FPS, EMA decode latency, RX/TX kbps, RTT, active codec,
//! security/TLS cipher, and negotiated channel readiness) for RDP sessions.

use pawsh_core::{DesktopCapabilities, DesktopTelemetry};
use std::time::{Duration, Instant};

/// Rolling telemetry window state owned exclusively by the RDP worker task.
#[derive(Debug)]
pub struct RdpTelemetryTracker {
    window_start: Instant,
    frames_in_window: u32,
    rx_bytes_in_window: u64,
    tx_bytes_in_window: u64,
    total_frames: u64,
    ema_decode_ms: f32,
    fps: f32,
    rx_kbps: f32,
    tx_kbps: f32,
    rtt_ms: Option<u32>,
    rects_last_frame: u32,
    width: u32,
    height: u32,
    color_depth_bits: u8,
    active_encoding: String,
    security_label: String,
    encrypted: bool,
    capabilities: DesktopCapabilities,
}

impl RdpTelemetryTracker {
    pub fn new(
        width: u32,
        height: u32,
        color_depth_bits: u8,
        capabilities: DesktopCapabilities,
    ) -> Self {
        Self {
            window_start: Instant::now(),
            frames_in_window: 0,
            rx_bytes_in_window: 0,
            tx_bytes_in_window: 0,
            total_frames: 0,
            ema_decode_ms: 0.0,
            fps: 0.0,
            rx_kbps: 0.0,
            tx_kbps: 0.0,
            rtt_ms: None,
            rects_last_frame: 0,
            width,
            height,
            color_depth_bits,
            active_encoding: "FastPath".to_string(),
            security_label: "Negotiating".to_string(),
            encrypted: false,
            capabilities,
        }
    }

    pub fn set_security(&mut self, label: impl Into<String>, encrypted: bool) {
        self.security_label = label.into();
        self.encrypted = encrypted;
        if encrypted {
            self.capabilities |= DesktopCapabilities::TLS_ENCRYPTED;
        }
    }

    /// Updates the active encoding label without allocating when unchanged.
    pub fn set_active_encoding(&mut self, label: &str) {
        if self.active_encoding != label {
            self.active_encoding.clear();
            self.active_encoding.push_str(label);
        }
    }

    pub fn set_dimensions(&mut self, width: u32, height: u32) {
        self.width = width;
        self.height = height;
    }

    pub fn set_rtt_ms(&mut self, rtt_ms: Option<u32>) {
        self.rtt_ms = rtt_ms;
    }

    pub fn set_capabilities(&mut self, caps: DesktopCapabilities) {
        self.capabilities = caps;
    }

    #[inline]
    pub fn record_rx(&mut self, bytes: usize) {
        self.rx_bytes_in_window = self.rx_bytes_in_window.saturating_add(bytes as u64);
    }

    #[inline]
    pub fn record_tx(&mut self, bytes: usize) {
        self.tx_bytes_in_window = self.tx_bytes_in_window.saturating_add(bytes as u64);
    }

    /// Records a decoded frame with decode wall-time duration and dirty rect count.
    pub fn record_frame(&mut self, decode_duration: Duration, rects: u32) {
        self.frames_in_window = self.frames_in_window.saturating_add(1);
        self.total_frames = self.total_frames.saturating_add(1);
        self.rects_last_frame = rects;
        let ms = decode_duration.as_secs_f32() * 1000.0;
        if self.total_frames == 1 {
            self.ema_decode_ms = ms;
        } else {
            self.ema_decode_ms = self.ema_decode_ms * 0.8 + ms * 0.2;
        }
    }

    /// Rolls the rate window if at least `min_interval` has elapsed, returning a fresh snapshot.
    pub fn maybe_roll_and_snapshot(&mut self, min_interval: Duration) -> Option<DesktopTelemetry> {
        let elapsed = self.window_start.elapsed();
        if elapsed < min_interval {
            return None;
        }
        let secs = elapsed.as_secs_f32().max(0.001);
        self.fps = (self.frames_in_window as f32) / secs;
        self.rx_kbps = ((self.rx_bytes_in_window as f32) * 8.0) / (secs * 1000.0);
        self.tx_kbps = ((self.tx_bytes_in_window as f32) * 8.0) / (secs * 1000.0);
        self.frames_in_window = 0;
        self.rx_bytes_in_window = 0;
        self.tx_bytes_in_window = 0;
        self.window_start = Instant::now();
        Some(self.snapshot())
    }

    pub fn snapshot(&self) -> DesktopTelemetry {
        DesktopTelemetry {
            fps: self.fps,
            rtt_ms: self.rtt_ms,
            decode_ms: self.ema_decode_ms,
            rx_kbps: self.rx_kbps,
            tx_kbps: self.tx_kbps,
            frames_received: self.total_frames,
            rects_last_frame: self.rects_last_frame,
            framebuffer_width: self.width,
            framebuffer_height: self.height,
            active_encoding: self.active_encoding.clone(),
            security_label: self.security_label.clone(),
            encrypted: self.encrypted,
            color_depth_bits: self.color_depth_bits,
            capabilities: self.capabilities,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn telemetry_tracks_ema_decode_and_bandwidth() {
        let mut tracker = RdpTelemetryTracker::new(
            1920,
            1080,
            32,
            DesktopCapabilities::DYNAMIC_RESIZE | DesktopCapabilities::CLIPBOARD_SYNC,
        );
        tracker.set_security("NLA/CredSSP · TLSv1_3", true);
        tracker.set_active_encoding("EGFX ClearCodec");
        tracker.record_rx(125_000);
        tracker.record_tx(1_250);
        tracker.record_frame(Duration::from_millis(2), 4);
        tracker.record_frame(Duration::from_millis(4), 2);

        let snap = tracker.snapshot();
        assert_eq!(snap.frames_received, 2);
        assert_eq!(snap.rects_last_frame, 2);
        assert!(snap.decode_ms > 2.0 && snap.decode_ms < 3.0);
        assert!(snap.encrypted);
        assert_eq!(snap.active_encoding, "EGFX ClearCodec");
    }
}
