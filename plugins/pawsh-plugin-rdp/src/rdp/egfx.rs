//! Pure-Rust MS-RDPEGFX (`Microsoft::Windows::RDS::Graphics`) client handler.
//!
//! Operates strictly without C/C++ OpenH264 (`h264_decoder = None`), letting `ironrdp-egfx`
//! automatically filter out AVC capability sets and negotiate pure-Rust ClearCodec,
//! RemoteFX Progressive, RemoteFX, Planar (RDP6), Alpha, Uncompressed, and ZGFX compression.

use ironrdp_egfx::client::{BitmapUpdate, GraphicsPipelineClient, GraphicsPipelineHandler};
use ironrdp_egfx::pdu::{
    CapabilitiesV8Flags, CapabilitiesV10Flags, CapabilitiesV103Flags, CapabilitiesV104Flags,
    CapabilitiesV107Flags, CapabilitySet, Codec1Type,
};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

/// Compact atomic representation of the most recently decoded EGFX codec for live telemetry.
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EgfxActiveCodec {
    #[default]
    None = 0,
    ClearCodec = 1,
    RemoteFxProgressive = 2,
    RemoteFx = 3,
    Planar = 4,
    Alpha = 5,
    Uncompressed = 6,
}

impl EgfxActiveCodec {
    #[inline]
    pub const fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::ClearCodec,
            2 => Self::RemoteFxProgressive,
            3 => Self::RemoteFx,
            4 => Self::Planar,
            5 => Self::Alpha,
            6 => Self::Uncompressed,
            _ => Self::None,
        }
    }

    #[inline]
    pub const fn label(self) -> &'static str {
        match self {
            Self::None => "EGFX",
            Self::ClearCodec => "EGFX ClearCodec",
            Self::RemoteFxProgressive => "EGFX RFX-Prog",
            Self::RemoteFx => "EGFX RemoteFX",
            Self::Planar => "EGFX Planar",
            Self::Alpha => "EGFX Alpha",
            Self::Uncompressed => "EGFX Raw",
        }
    }
}

/// Lock-free telemetry handle updated directly by [`PawshEgfxHandler`].
#[derive(Debug, Default)]
pub struct EgfxTelemetryHandle {
    active: AtomicBool,
    last_codec: AtomicU8,
}

impl EgfxTelemetryHandle {
    pub fn new() -> Self {
        Self::default()
    }

    #[inline]
    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::Acquire)
    }

    #[inline]
    pub fn last_codec(&self) -> EgfxActiveCodec {
        EgfxActiveCodec::from_u8(self.last_codec.load(Ordering::Acquire))
    }

    #[inline]
    fn set_active(&self, active: bool) {
        self.active.store(active, Ordering::Release);
    }

    #[inline]
    fn record_codec(&self, codec: EgfxActiveCodec) {
        self.last_codec.store(codec as u8, Ordering::Release);
    }
}

/// Pure-Rust EGFX [`GraphicsPipelineHandler`] tracking negotiated state and active codec.
pub struct PawshEgfxHandler {
    small_cache: bool,
    telemetry: Arc<EgfxTelemetryHandle>,
}

impl PawshEgfxHandler {
    pub fn new(small_cache: bool, telemetry: Arc<EgfxTelemetryHandle>) -> Self {
        Self {
            small_cache,
            telemetry,
        }
    }

    /// Constructs a pure-Rust [`GraphicsPipelineClient`] with no H.264/OpenH264 dependency.
    pub fn build_client(
        small_cache: bool,
        telemetry: Arc<EgfxTelemetryHandle>,
    ) -> GraphicsPipelineClient {
        GraphicsPipelineClient::new(Box::new(Self::new(small_cache, telemetry)), None)
    }
}

impl GraphicsPipelineHandler for PawshEgfxHandler {
    fn capabilities(&self) -> Vec<CapabilitySet> {
        // Explicitly advertise pure-Rust EGFX capability sets (V10.7 down to V8) with AVC disabled.
        let v107_flags = if self.small_cache {
            CapabilitiesV107Flags::AVC_DISABLED | CapabilitiesV107Flags::SMALL_CACHE
        } else {
            CapabilitiesV107Flags::AVC_DISABLED
        };
        let v104_flags = if self.small_cache {
            CapabilitiesV104Flags::AVC_DISABLED | CapabilitiesV104Flags::SMALL_CACHE
        } else {
            CapabilitiesV104Flags::AVC_DISABLED
        };
        let v10_flags = if self.small_cache {
            CapabilitiesV10Flags::AVC_DISABLED | CapabilitiesV10Flags::SMALL_CACHE
        } else {
            CapabilitiesV10Flags::AVC_DISABLED
        };
        let v8_flags = if self.small_cache {
            CapabilitiesV8Flags::SMALL_CACHE
        } else {
            CapabilitiesV8Flags::empty()
        };

        vec![
            CapabilitySet::V10_7 { flags: v107_flags },
            CapabilitySet::V10_6 { flags: v104_flags },
            CapabilitySet::V10_5 { flags: v104_flags },
            CapabilitySet::V10_4 { flags: v104_flags },
            CapabilitySet::V10_3 {
                flags: CapabilitiesV103Flags::AVC_DISABLED,
            },
            CapabilitySet::V10_2 { flags: v10_flags },
            CapabilitySet::V10 { flags: v10_flags },
            CapabilitySet::V8 { flags: v8_flags },
        ]
    }

    fn on_capabilities_confirmed(&mut self, caps: &CapabilitySet) {
        self.telemetry.set_active(true);
        tracing::debug!(
            ?caps,
            "RDP EGFX capabilities confirmed (pure-Rust pipeline)"
        );
    }

    fn on_bitmap_updated(&mut self, update: &BitmapUpdate) {
        let codec = match update.codec_id {
            Codec1Type::ClearCodec => EgfxActiveCodec::ClearCodec,
            Codec1Type::RemoteFx => EgfxActiveCodec::RemoteFx,
            Codec1Type::Planar => EgfxActiveCodec::Planar,
            Codec1Type::Alpha => EgfxActiveCodec::Alpha,
            Codec1Type::Uncompressed => EgfxActiveCodec::Uncompressed,
            _ => EgfxActiveCodec::RemoteFxProgressive,
        };
        self.telemetry.record_codec(codec);
    }

    fn on_close(&mut self) {
        self.telemetry.set_active(false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ironrdp_egfx::pdu::{
        CapabilitiesV10Flags, CapabilitiesV81Flags, CapabilitiesV103Flags, CapabilitiesV104Flags,
        CapabilitiesV107Flags,
    };

    #[test]
    fn advertised_egfx_capabilities_never_request_avc_h264() {
        let telemetry = Arc::new(EgfxTelemetryHandle::new());
        let handler = PawshEgfxHandler::new(true, Arc::clone(&telemetry));
        let caps = handler.capabilities();
        assert_ne!(caps.len(), 0);
        for cap in &caps {
            match cap {
                CapabilitySet::V8 { .. } => {}
                CapabilitySet::V8_1 { flags } => {
                    assert!(
                        !flags.contains(CapabilitiesV81Flags::AVC420_ENABLED),
                        "pure-Rust EGFX must not advertise AVC420: {cap:?}"
                    );
                }
                CapabilitySet::V10 { flags } | CapabilitySet::V10_2 { flags } => {
                    assert!(
                        flags.contains(CapabilitiesV10Flags::AVC_DISABLED),
                        "pure-Rust EGFX must set AVC_DISABLED: {cap:?}"
                    );
                }
                CapabilitySet::V10_3 { flags } => {
                    assert!(
                        flags.contains(CapabilitiesV103Flags::AVC_DISABLED),
                        "pure-Rust EGFX must set AVC_DISABLED: {cap:?}"
                    );
                }
                CapabilitySet::V10_4 { flags }
                | CapabilitySet::V10_5 { flags }
                | CapabilitySet::V10_6 { flags }
                | CapabilitySet::V10_6Err { flags } => {
                    assert!(
                        flags.contains(CapabilitiesV104Flags::AVC_DISABLED),
                        "pure-Rust EGFX must set AVC_DISABLED: {cap:?}"
                    );
                }
                CapabilitySet::V10_7 { flags } => {
                    assert!(
                        flags.contains(CapabilitiesV107Flags::AVC_DISABLED),
                        "pure-Rust EGFX must set AVC_DISABLED: {cap:?}"
                    );
                }
                other => {
                    panic!("pure-Rust EGFX must not advertise AVC-only capability set: {other:?}");
                }
            }
        }
        assert!(!telemetry.is_active());
    }

    #[test]
    fn small_cache_flag_tracks_disabled_bitmap_caching_accurately() {
        let telemetry = Arc::new(EgfxTelemetryHandle::new());

        // Bitmap caching ON -> small_cache == false -> SMALL_CACHE omitted on V10.7.
        let full_cache_caps = PawshEgfxHandler::new(false, Arc::clone(&telemetry)).capabilities();
        assert!(full_cache_caps.iter().any(|cap| matches!(
            cap,
            CapabilitySet::V10_7 { flags } if !flags.contains(CapabilitiesV107Flags::SMALL_CACHE)
        )));

        // Bitmap caching OFF -> small_cache == true -> SMALL_CACHE set on V10.7.
        let small_cache_caps = PawshEgfxHandler::new(true, telemetry).capabilities();
        assert!(small_cache_caps.iter().any(|cap| matches!(
            cap,
            CapabilitySet::V10_7 { flags } if flags.contains(CapabilitiesV107Flags::SMALL_CACHE)
        )));
    }
}
