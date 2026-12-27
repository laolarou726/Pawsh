//! Pure-Rust MS-RDPEA (`rdpsnd`) Local Audio Playback static virtual channel for Pawsh.
//!
//! # Pure-Rust `AudioSink` Architecture
//! Pawsh enforces a 100% pure-Rust dependency graph with zero C/ALSA/CoreAudio/CMake toolchains.
//! [`PawshRdpsndProcessor`] implements the complete MS-RDPEA wire protocol (`SNDC_FORMATS`,
//! `SNDC_TRAINING`, `SNDC_WAVE` + paired raw `WaveData`, `SNDC_WAVE2`, `SNDC_WAVECONFIRM`,
//! `SNDC_SETVOLUME`, `SNDC_QUALITYMODE`, `SNDC_CLOSE`), validates and decodes 8-bit/16-bit PCM
//! frames with strict upper-bound caps, applies stereo volume scaling and live muting, and
//! dispatches every validated [`PcmAudioFrame`] to a pluggable [`AudioSink`] backend:
//! - [`BufferedAudioSink`]: default lock-safe bounded ring-buffer PCM sink with live
//!   `muted: AtomicBool`, stereo `u16` volume scaling, frame drop accounting, and zero native C
//!   dependencies — ready for future pure-Rust audio output consumers or test inspection.
//! - [`NullAudioSink`]: zero-retention counter sink for headless/benchmark execution.
//!
//! Even when muted, `SNDC_WAVECONFIRM` acknowledgements are still emitted on time so the remote
//! Windows audio clock never stalls or buffers unbounded audio on the server.

use ironrdp_core::impl_as_any;
use ironrdp_pdu::gcc::{ChannelName, ChannelOptions};
use ironrdp_pdu::{PduResult, pdu_other_err};
use ironrdp_svc::{CompressionCondition, SvcClientProcessor, SvcMessage, SvcProcessor};
use parking_lot::Mutex;
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU64, Ordering};
use thiserror::Error;

/// Static virtual channel name for MS-RDPEA (`"rdpsnd\0\0"`).
pub const RDPSND_CHANNEL_NAME: ChannelName = ChannelName::from_static(b"rdpsnd\0\0");

/// Maximum reassembled `rdpsnd` static virtual channel message (`2 MiB`).
pub const MAX_RDPSND_MESSAGE_BYTES: usize = 2 * 1024 * 1024;

/// Maximum PCM payload bytes accepted in a single wave frame (`1 MiB`).
pub const MAX_RDPSND_PCM_FRAME_BYTES: usize = 1024 * 1024;

/// Default maximum buffered frames inside [`BufferedAudioSink`].
pub const DEFAULT_AUDIO_RING_CAPACITY: usize = 64;

/// Default maximum total PCM bytes retained inside [`BufferedAudioSink`] (`2 MiB`).
pub const DEFAULT_AUDIO_RING_MAX_BYTES: usize = 2 * 1024 * 1024;

// --- MS-RDPEA Message Types ---
pub const SNDC_CLOSE: u8 = 0x01;
pub const SNDC_WAVE: u8 = 0x02;
pub const SNDC_SETVOLUME: u8 = 0x03;
pub const SNDC_SETPITCH: u8 = 0x04;
pub const SNDC_WAVECONFIRM: u8 = 0x05;
pub const SNDC_TRAINING: u8 = 0x06;
pub const SNDC_FORMATS: u8 = 0x07;
pub const SNDC_QUALITYMODE: u8 = 0x0C;
pub const SNDC_WAVE2: u8 = 0x0D;

// --- Capabilities & Format Constants ---
pub const TSSNDCAPS_ALIVE: u32 = 0x0000_0001;
pub const TSSNDCAPS_VOLUME: u32 = 0x0000_0002;
pub const WAVE_FORMAT_PCM: u16 = 0x0001;
pub const QUALITY_MODE_HIGH: u16 = 0x0002;
pub const CLIENT_RDPSND_VERSION: u16 = 8;

/// Errors produced by MS-RDPEA PDU decoding or PCM frame validation.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum RdpsndError {
    #[error("truncated MS-RDPEA PDU: {0}")]
    Truncated(&'static str),
    #[error("malformed MS-RDPEA PDU: {0}")]
    Malformed(String),
    #[error("PCM frame exceeds limit ({actual} > {max} bytes)")]
    FrameTooLarge { actual: usize, max: usize },
    #[error("unsupported or unaligned PCM format: {0}")]
    InvalidPcm(String),
}

/// MS-RDPEA `AUDIO_FORMAT` descriptor (18-byte fixed header + optional `cbSize` extra data).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct AudioFormat {
    pub format_tag: u16,
    pub channels: u16,
    pub samples_per_sec: u32,
    pub avg_bytes_per_sec: u32,
    pub block_align: u16,
    pub bits_per_sample: u16,
    pub extra_data: Vec<u8>,
}

impl AudioFormat {
    /// Standard 44.1 kHz, 16-bit signed stereo PCM.
    pub fn pcm_44100_stereo_16bit() -> Self {
        Self::pcm(2, 44_100, 16)
    }

    /// Standard 48 kHz, 16-bit signed stereo PCM.
    pub fn pcm_48000_stereo_16bit() -> Self {
        Self::pcm(2, 48_000, 16)
    }

    /// Constructs a canonical uncompressed PCM format descriptor.
    pub fn pcm(channels: u16, samples_per_sec: u32, bits_per_sample: u16) -> Self {
        let block_align = channels.saturating_mul(bits_per_sample / 8);
        let avg_bytes_per_sec = samples_per_sec.saturating_mul(u32::from(block_align));
        Self {
            format_tag: WAVE_FORMAT_PCM,
            channels,
            samples_per_sec,
            avg_bytes_per_sec,
            block_align,
            bits_per_sample,
            extra_data: Vec::new(),
        }
    }

    /// Returns `true` if this format is supported uncompressed 8-bit or 16-bit mono/stereo PCM.
    pub fn is_supported_pcm(&self) -> bool {
        if self.format_tag != WAVE_FORMAT_PCM {
            return false;
        }
        if !(1..=2).contains(&self.channels) {
            return false;
        }
        if !matches!(self.bits_per_sample, 8 | 16) {
            return false;
        }
        if !(8_000..=192_000).contains(&self.samples_per_sec) {
            return false;
        }
        let expected_align = self.channels.saturating_mul(self.bits_per_sample / 8);
        self.block_align == expected_align && expected_align > 0
    }

    /// Validates that `samples` matches this format's block alignment and bounded frame cap.
    pub fn validate_pcm_payload(&self, samples: &[u8]) -> Result<(), RdpsndError> {
        if !self.is_supported_pcm() {
            return Err(RdpsndError::InvalidPcm(format!(
                "tag=0x{:04x} ch={} bits={} rate={}",
                self.format_tag, self.channels, self.bits_per_sample, self.samples_per_sec
            )));
        }
        if samples.len() > MAX_RDPSND_PCM_FRAME_BYTES {
            return Err(RdpsndError::FrameTooLarge {
                actual: samples.len(),
                max: MAX_RDPSND_PCM_FRAME_BYTES,
            });
        }
        let align = usize::from(self.block_align);
        if align == 0 || !samples.len().is_multiple_of(align) {
            return Err(RdpsndError::InvalidPcm(format!(
                "payload length {} is not aligned to block_align {align}",
                samples.len()
            )));
        }
        Ok(())
    }

    pub fn encode(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.format_tag.to_le_bytes());
        out.extend_from_slice(&self.channels.to_le_bytes());
        out.extend_from_slice(&self.samples_per_sec.to_le_bytes());
        out.extend_from_slice(&self.avg_bytes_per_sec.to_le_bytes());
        out.extend_from_slice(&self.block_align.to_le_bytes());
        out.extend_from_slice(&self.bits_per_sample.to_le_bytes());
        let cb_size = u16::try_from(self.extra_data.len()).unwrap_or(0);
        out.extend_from_slice(&cb_size.to_le_bytes());
        out.extend_from_slice(&self.extra_data[..usize::from(cb_size)]);
    }

    pub fn decode(data: &[u8], offset: &mut usize) -> Result<Self, RdpsndError> {
        if *offset + 18 > data.len() {
            return Err(RdpsndError::Truncated("AUDIO_FORMAT header"));
        }
        let format_tag = read_u16_le(data, *offset)?;
        let channels = read_u16_le(data, *offset + 2)?;
        let samples_per_sec = read_u32_le(data, *offset + 4)?;
        let avg_bytes_per_sec = read_u32_le(data, *offset + 8)?;
        let block_align = read_u16_le(data, *offset + 12)?;
        let bits_per_sample = read_u16_le(data, *offset + 14)?;
        let cb_size = usize::from(read_u16_le(data, *offset + 16)?);
        *offset += 18;
        if *offset + cb_size > data.len() {
            return Err(RdpsndError::Truncated("AUDIO_FORMAT extra_data"));
        }
        let extra_data = data[*offset..*offset + cb_size].to_vec();
        *offset += cb_size;
        Ok(Self {
            format_tag,
            channels,
            samples_per_sec,
            avg_bytes_per_sec,
            block_align,
            bits_per_sample,
            extra_data,
        })
    }
}

/// Decoded/encodable MS-RDPEA PDU (`SNDPROLOG` + body).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RdpsndPdu {
    Formats {
        flags: u32,
        volume: u32,
        pitch: u32,
        dgram_port: u16,
        last_block_confirmed: u8,
        version: u16,
        formats: Vec<AudioFormat>,
    },
    Training {
        timestamp: u16,
        pack_size: u16,
    },
    WaveInfo {
        timestamp: u16,
        format_no: u16,
        block_no: u8,
        initial_data: [u8; 4],
        /// Total wave payload length advertised by `BodySize - 12` (includes `initial_data` + trailing PDU).
        total_data_len: usize,
    },
    Wave2 {
        timestamp: u16,
        format_no: u16,
        block_no: u8,
        audio_timestamp: u32,
        data: Vec<u8>,
    },
    WaveConfirm {
        timestamp: u16,
        confirmed_block_no: u8,
    },
    SetVolume {
        left: u16,
        right: u16,
    },
    QualityMode {
        mode: u16,
    },
    Close,
}

impl RdpsndPdu {
    pub fn decode(data: &[u8]) -> Result<Self, RdpsndError> {
        if data.len() < 4 {
            return Err(RdpsndError::Truncated("SNDPROLOG header"));
        }
        let msg_type = data[0];
        let body_size = usize::from(read_u16_le(data, 2)?);
        let body = &data[4..];

        match msg_type {
            SNDC_CLOSE => Ok(Self::Close),
            SNDC_FORMATS => {
                if body.len() < 20 {
                    return Err(RdpsndError::Truncated("SNDC_FORMATS header"));
                }
                let flags = read_u32_le(body, 0)?;
                let volume = read_u32_le(body, 4)?;
                let pitch = read_u32_le(body, 8)?;
                let dgram_port = read_u16_le(body, 12)?;
                let num_formats = usize::from(read_u16_le(body, 14)?);
                let last_block_confirmed = body[16];
                let version = read_u16_le(body, 17)?;
                // body[19] is bPad
                if num_formats > 256 {
                    return Err(RdpsndError::Malformed(format!(
                        "excessive audio format count {num_formats}"
                    )));
                }
                let mut offset = 20usize;
                let mut formats = Vec::with_capacity(num_formats);
                for _ in 0..num_formats {
                    formats.push(AudioFormat::decode(body, &mut offset)?);
                }
                Ok(Self::Formats {
                    flags,
                    volume,
                    pitch,
                    dgram_port,
                    last_block_confirmed,
                    version,
                    formats,
                })
            }
            SNDC_TRAINING => {
                if body.len() < 4 {
                    return Err(RdpsndError::Truncated("SNDC_TRAINING"));
                }
                Ok(Self::Training {
                    timestamp: read_u16_le(body, 0)?,
                    pack_size: read_u16_le(body, 2)?,
                })
            }
            SNDC_WAVE => {
                if body.len() < 12 {
                    return Err(RdpsndError::Truncated("SNDC_WAVE"));
                }
                let timestamp = read_u16_le(body, 0)?;
                let format_no = read_u16_le(body, 2)?;
                let block_no = body[4];
                let mut initial_data = [0u8; 4];
                initial_data.copy_from_slice(&body[8..12]);
                let total_data_len = body_size.saturating_sub(8);
                Ok(Self::WaveInfo {
                    timestamp,
                    format_no,
                    block_no,
                    initial_data,
                    total_data_len,
                })
            }
            SNDC_WAVE2 => {
                if body.len() < 12 {
                    return Err(RdpsndError::Truncated("SNDC_WAVE2"));
                }
                let timestamp = read_u16_le(body, 0)?;
                let format_no = read_u16_le(body, 2)?;
                let block_no = body[4];
                let audio_timestamp = read_u32_le(body, 8)?;
                let expected_pcm = body_size.saturating_sub(12);
                let avail = body.len().saturating_sub(12);
                let pcm_len = if body_size >= 12 {
                    expected_pcm.min(avail)
                } else {
                    avail
                };
                if pcm_len > MAX_RDPSND_PCM_FRAME_BYTES {
                    return Err(RdpsndError::FrameTooLarge {
                        actual: pcm_len,
                        max: MAX_RDPSND_PCM_FRAME_BYTES,
                    });
                }
                Ok(Self::Wave2 {
                    timestamp,
                    format_no,
                    block_no,
                    audio_timestamp,
                    data: body[12..12 + pcm_len].to_vec(),
                })
            }
            SNDC_WAVECONFIRM => {
                if body.len() < 4 {
                    return Err(RdpsndError::Truncated("SNDC_WAVECONFIRM"));
                }
                Ok(Self::WaveConfirm {
                    timestamp: read_u16_le(body, 0)?,
                    confirmed_block_no: body[2],
                })
            }
            SNDC_SETVOLUME => {
                if body.len() < 4 {
                    return Err(RdpsndError::Truncated("SNDC_SETVOLUME"));
                }
                Ok(Self::SetVolume {
                    left: read_u16_le(body, 0)?,
                    right: read_u16_le(body, 2)?,
                })
            }
            SNDC_QUALITYMODE => {
                if body.len() < 4 {
                    return Err(RdpsndError::Truncated("SNDC_QUALITYMODE"));
                }
                Ok(Self::QualityMode {
                    mode: read_u16_le(body, 0)?,
                })
            }
            other => Err(RdpsndError::Malformed(format!(
                "unsupported MS-RDPEA message type 0x{other:02x}"
            ))),
        }
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut body = Vec::new();
        let msg_type = match self {
            Self::Formats {
                flags,
                volume,
                pitch,
                dgram_port,
                last_block_confirmed,
                version,
                formats,
            } => {
                body.extend_from_slice(&flags.to_le_bytes());
                body.extend_from_slice(&volume.to_le_bytes());
                body.extend_from_slice(&pitch.to_le_bytes());
                body.extend_from_slice(&dgram_port.to_le_bytes());
                let count = u16::try_from(formats.len()).unwrap_or(u16::MAX);
                body.extend_from_slice(&count.to_le_bytes());
                body.push(*last_block_confirmed);
                body.extend_from_slice(&version.to_le_bytes());
                body.push(0); // bPad
                for fmt in formats {
                    fmt.encode(&mut body);
                }
                SNDC_FORMATS
            }
            Self::Training {
                timestamp,
                pack_size,
            } => {
                body.extend_from_slice(&timestamp.to_le_bytes());
                body.extend_from_slice(&pack_size.to_le_bytes());
                SNDC_TRAINING
            }
            Self::WaveInfo {
                timestamp,
                format_no,
                block_no,
                initial_data,
                total_data_len,
            } => {
                body.extend_from_slice(&timestamp.to_le_bytes());
                body.extend_from_slice(&format_no.to_le_bytes());
                body.push(*block_no);
                body.extend_from_slice(&[0u8; 3]);
                body.extend_from_slice(initial_data);
                let advertised =
                    u16::try_from(total_data_len.saturating_add(8)).unwrap_or(u16::MAX);
                let mut out = Vec::with_capacity(4 + body.len());
                out.push(SNDC_WAVE);
                out.push(0);
                out.extend_from_slice(&advertised.to_le_bytes());
                out.extend_from_slice(&body);
                return out;
            }
            Self::Wave2 {
                timestamp,
                format_no,
                block_no,
                audio_timestamp,
                data,
            } => {
                body.extend_from_slice(&timestamp.to_le_bytes());
                body.extend_from_slice(&format_no.to_le_bytes());
                body.push(*block_no);
                body.extend_from_slice(&[0u8; 3]);
                body.extend_from_slice(&audio_timestamp.to_le_bytes());
                body.extend_from_slice(data);
                SNDC_WAVE2
            }
            Self::WaveConfirm {
                timestamp,
                confirmed_block_no,
            } => {
                body.extend_from_slice(&timestamp.to_le_bytes());
                body.push(*confirmed_block_no);
                body.push(0); // bPad
                SNDC_WAVECONFIRM
            }
            Self::SetVolume { left, right } => {
                let packed = u32::from(*left) | (u32::from(*right) << 16);
                body.extend_from_slice(&packed.to_le_bytes());
                SNDC_SETVOLUME
            }
            Self::QualityMode { mode } => {
                body.extend_from_slice(&mode.to_le_bytes());
                body.extend_from_slice(&0u16.to_le_bytes()); // Reserved
                SNDC_QUALITYMODE
            }
            Self::Close => SNDC_CLOSE,
        };

        let body_len = u16::try_from(body.len()).unwrap_or(u16::MAX);
        let mut out = Vec::with_capacity(4 + body.len());
        out.push(msg_type);
        out.push(0); // bPad
        out.extend_from_slice(&body_len.to_le_bytes());
        out.extend_from_slice(&body);
        out
    }
}

// ---------------------------------------------------------------------------
// Pure-Rust AudioSink Abstraction & Sinks
// ---------------------------------------------------------------------------

/// Decoded, validated PCM audio frame ready for playback or buffering.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PcmAudioFrame {
    pub format: AudioFormat,
    pub timestamp_ms: u16,
    pub audio_timestamp_ms: Option<u32>,
    pub block_no: u8,
    pub samples: Vec<u8>,
}

/// Snapshot of runtime counters tracked by an [`AudioSink`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AudioSinkStats {
    pub frames_received: u64,
    pub frames_played: u64,
    pub frames_muted: u64,
    pub frames_dropped: u64,
    pub bytes_received: u64,
    pub buffered_frames: usize,
    pub muted: bool,
    pub volume_left: u16,
    pub volume_right: u16,
}

/// Pluggable pure-Rust audio output backend receiving validated PCM frames from `rdpsnd`.
pub trait AudioSink: Send + Sync + std::fmt::Debug {
    fn set_muted(&self, muted: bool);
    fn is_muted(&self) -> bool;
    fn set_volume(&self, left: u16, right: u16);
    fn volume(&self) -> (u16, u16);
    fn write_pcm(&self, frame: PcmAudioFrame);
    fn close(&self);
    fn stats(&self) -> AudioSinkStats;
}

/// Zero-allocation pure-Rust audio sink tracking mute state, volume, and stats counters.
#[derive(Debug)]
pub struct NullAudioSink {
    muted: AtomicBool,
    volume_left: AtomicU16,
    volume_right: AtomicU16,
    frames_received: AtomicU64,
    frames_played: AtomicU64,
    frames_muted: AtomicU64,
    bytes_received: AtomicU64,
}

impl Default for NullAudioSink {
    fn default() -> Self {
        Self::new(false)
    }
}

impl NullAudioSink {
    pub fn new(initially_muted: bool) -> Self {
        Self {
            muted: AtomicBool::new(initially_muted),
            volume_left: AtomicU16::new(u16::MAX),
            volume_right: AtomicU16::new(u16::MAX),
            frames_received: AtomicU64::new(0),
            frames_played: AtomicU64::new(0),
            frames_muted: AtomicU64::new(0),
            bytes_received: AtomicU64::new(0),
        }
    }
}

impl AudioSink for NullAudioSink {
    fn set_muted(&self, muted: bool) {
        self.muted.store(muted, Ordering::Release);
    }

    fn is_muted(&self) -> bool {
        self.muted.load(Ordering::Acquire)
    }

    fn set_volume(&self, left: u16, right: u16) {
        self.volume_left.store(left, Ordering::Release);
        self.volume_right.store(right, Ordering::Release);
    }

    fn volume(&self) -> (u16, u16) {
        (
            self.volume_left.load(Ordering::Acquire),
            self.volume_right.load(Ordering::Acquire),
        )
    }

    fn write_pcm(&self, frame: PcmAudioFrame) {
        self.frames_received.fetch_add(1, Ordering::AcqRel);
        self.bytes_received.fetch_add(
            u64::try_from(frame.samples.len()).unwrap_or(0),
            Ordering::AcqRel,
        );
        if self.is_muted() {
            self.frames_muted.fetch_add(1, Ordering::AcqRel);
        } else {
            self.frames_played.fetch_add(1, Ordering::AcqRel);
        }
    }

    fn close(&self) {}

    fn stats(&self) -> AudioSinkStats {
        let (volume_left, volume_right) = self.volume();
        AudioSinkStats {
            frames_received: self.frames_received.load(Ordering::Acquire),
            frames_played: self.frames_played.load(Ordering::Acquire),
            frames_muted: self.frames_muted.load(Ordering::Acquire),
            frames_dropped: 0,
            bytes_received: self.bytes_received.load(Ordering::Acquire),
            buffered_frames: 0,
            muted: self.is_muted(),
            volume_left,
            volume_right,
        }
    }
}

#[derive(Debug, Default)]
struct RingState {
    queue: VecDeque<PcmAudioFrame>,
    total_bytes: usize,
}

/// Platform-safe pure-Rust bounded ring-buffer [`AudioSink`] supporting live mute toggling,
/// stereo 8-bit/16-bit PCM volume scaling, and deterministic memory bounds.
#[derive(Debug)]
pub struct BufferedAudioSink {
    muted: AtomicBool,
    volume_left: AtomicU16,
    volume_right: AtomicU16,
    max_frames: usize,
    max_bytes: usize,
    ring: Mutex<RingState>,
    frames_received: AtomicU64,
    frames_played: AtomicU64,
    frames_muted: AtomicU64,
    frames_dropped: AtomicU64,
    bytes_received: AtomicU64,
}

impl Default for BufferedAudioSink {
    fn default() -> Self {
        Self::new(
            false,
            DEFAULT_AUDIO_RING_CAPACITY,
            DEFAULT_AUDIO_RING_MAX_BYTES,
        )
    }
}

impl BufferedAudioSink {
    pub fn new(initially_muted: bool, max_frames: usize, max_bytes: usize) -> Self {
        Self {
            muted: AtomicBool::new(initially_muted),
            volume_left: AtomicU16::new(u16::MAX),
            volume_right: AtomicU16::new(u16::MAX),
            max_frames: max_frames.max(1),
            max_bytes: max_bytes.max(1024),
            ring: Mutex::new(RingState::default()),
            frames_received: AtomicU64::new(0),
            frames_played: AtomicU64::new(0),
            frames_muted: AtomicU64::new(0),
            frames_dropped: AtomicU64::new(0),
            bytes_received: AtomicU64::new(0),
        }
    }

    /// Drains all currently buffered PCM frames (for downstream audio consumers or unit tests).
    pub fn drain_frames(&self) -> Vec<PcmAudioFrame> {
        let mut ring = self.ring.lock();
        ring.total_bytes = 0;
        ring.queue.drain(..).collect()
    }
}

impl AudioSink for BufferedAudioSink {
    fn set_muted(&self, muted: bool) {
        self.muted.store(muted, Ordering::Release);
    }

    fn is_muted(&self) -> bool {
        self.muted.load(Ordering::Acquire)
    }

    fn set_volume(&self, left: u16, right: u16) {
        self.volume_left.store(left, Ordering::Release);
        self.volume_right.store(right, Ordering::Release);
    }

    fn volume(&self) -> (u16, u16) {
        (
            self.volume_left.load(Ordering::Acquire),
            self.volume_right.load(Ordering::Acquire),
        )
    }

    fn write_pcm(&self, mut frame: PcmAudioFrame) {
        self.frames_received.fetch_add(1, Ordering::AcqRel);
        self.bytes_received.fetch_add(
            u64::try_from(frame.samples.len()).unwrap_or(0),
            Ordering::AcqRel,
        );

        if self.is_muted() {
            self.frames_muted.fetch_add(1, Ordering::AcqRel);
            return;
        }

        let (left, right) = self.volume();
        if left != u16::MAX || right != u16::MAX {
            apply_pcm_volume_scaling(&frame.format, &mut frame.samples, left, right);
        }

        let frame_bytes = frame.samples.len();
        let mut ring = self.ring.lock();
        while ring.queue.len() >= self.max_frames
            || (ring.total_bytes.saturating_add(frame_bytes) > self.max_bytes
                && !ring.queue.is_empty())
        {
            if let Some(evicted) = ring.queue.pop_front() {
                ring.total_bytes = ring.total_bytes.saturating_sub(evicted.samples.len());
                self.frames_dropped.fetch_add(1, Ordering::AcqRel);
            }
        }
        if frame_bytes <= self.max_bytes {
            ring.total_bytes = ring.total_bytes.saturating_add(frame_bytes);
            ring.queue.push_back(frame);
            self.frames_played.fetch_add(1, Ordering::AcqRel);
        } else {
            self.frames_dropped.fetch_add(1, Ordering::AcqRel);
        }
    }

    fn close(&self) {
        let mut ring = self.ring.lock();
        ring.queue.clear();
        ring.total_bytes = 0;
    }

    fn stats(&self) -> AudioSinkStats {
        let (volume_left, volume_right) = self.volume();
        let buffered_frames = self.ring.lock().queue.len();
        AudioSinkStats {
            frames_received: self.frames_received.load(Ordering::Acquire),
            frames_played: self.frames_played.load(Ordering::Acquire),
            frames_muted: self.frames_muted.load(Ordering::Acquire),
            frames_dropped: self.frames_dropped.load(Ordering::Acquire),
            bytes_received: self.bytes_received.load(Ordering::Acquire),
            buffered_frames,
            muted: self.is_muted(),
            volume_left,
            volume_right,
        }
    }
}

/// Scales 16-bit signed LE PCM or 8-bit unsigned PCM in place by stereo `(left, right)` gains
/// in `[0, u16::MAX]`.
pub fn apply_pcm_volume_scaling(format: &AudioFormat, samples: &mut [u8], left: u16, right: u16) {
    let mono_gain = u32::from(left).midpoint(u32::from(right));
    match (format.bits_per_sample, format.channels) {
        (16, 1) => {
            for chunk in samples.as_chunks_mut::<2>().0 {
                let sample = i32::from(i16::from_le_bytes(*chunk));
                let scaled = (sample * i32::try_from(mono_gain).unwrap_or(0)) / i32::from(u16::MAX);
                let clamped = i16::try_from(scaled.clamp(i32::from(i16::MIN), i32::from(i16::MAX)))
                    .unwrap_or(0);
                *chunk = clamped.to_le_bytes();
            }
        }
        (16, 2) => {
            let l_gain = i32::from(left);
            let r_gain = i32::from(right);
            for frame in samples.as_chunks_mut::<4>().0 {
                let l = i32::from(i16::from_le_bytes([frame[0], frame[1]]));
                let r = i32::from(i16::from_le_bytes([frame[2], frame[3]]));
                let sl = (l * l_gain) / i32::from(u16::MAX);
                let sr = (r * r_gain) / i32::from(u16::MAX);
                let cl =
                    i16::try_from(sl.clamp(i32::from(i16::MIN), i32::from(i16::MAX))).unwrap_or(0);
                let cr =
                    i16::try_from(sr.clamp(i32::from(i16::MIN), i32::from(i16::MAX))).unwrap_or(0);
                frame[0..2].copy_from_slice(&cl.to_le_bytes());
                frame[2..4].copy_from_slice(&cr.to_le_bytes());
            }
        }
        (8, 1) => {
            let gain = i32::try_from(mono_gain).unwrap_or(0);
            for byte in samples.iter_mut() {
                let centered = i32::from(*byte) - 128;
                let scaled = ((centered * gain) / i32::from(u16::MAX) + 128).clamp(0, 255);
                *byte = u8::try_from(scaled).unwrap_or(128);
            }
        }
        (8, 2) => {
            let l_gain = i32::from(left);
            let r_gain = i32::from(right);
            for frame in samples.as_chunks_mut::<2>().0 {
                let cl = i32::from(frame[0]) - 128;
                let cr = i32::from(frame[1]) - 128;
                let sl = ((cl * l_gain) / i32::from(u16::MAX) + 128).clamp(0, 255);
                let sr = ((cr * r_gain) / i32::from(u16::MAX) + 128).clamp(0, 255);
                frame[0] = u8::try_from(sl).unwrap_or(128);
                frame[1] = u8::try_from(sr).unwrap_or(128);
            }
        }
        _ => {}
    }
}

// ---------------------------------------------------------------------------
// Shared Handle & Static Virtual Channel Processor
// ---------------------------------------------------------------------------

/// Thread-safe handle shared between [`PawshRdpsndProcessor`] and `RdpSession` for live mute
/// control and session diagnostics.
#[derive(Debug)]
pub struct RdpAudioShared {
    sink: Arc<dyn AudioSink>,
    ready: AtomicBool,
    negotiated_version: AtomicU16,
    active_format: Mutex<Option<AudioFormat>>,
}

impl RdpAudioShared {
    pub fn new(sink: Arc<dyn AudioSink>) -> Self {
        Self {
            sink,
            ready: AtomicBool::new(false),
            negotiated_version: AtomicU16::new(0),
            active_format: Mutex::new(None),
        }
    }

    pub fn with_default_buffered_sink(initially_muted: bool) -> Self {
        Self::new(Arc::new(BufferedAudioSink::new(
            initially_muted,
            DEFAULT_AUDIO_RING_CAPACITY,
            DEFAULT_AUDIO_RING_MAX_BYTES,
        )))
    }

    #[inline]
    pub fn is_ready(&self) -> bool {
        self.ready.load(Ordering::Acquire)
    }

    #[inline]
    pub fn set_muted(&self, muted: bool) {
        self.sink.set_muted(muted);
    }

    #[inline]
    pub fn is_muted(&self) -> bool {
        self.sink.is_muted()
    }

    #[inline]
    pub fn negotiated_version(&self) -> u16 {
        self.negotiated_version.load(Ordering::Acquire)
    }

    #[inline]
    pub fn stats(&self) -> AudioSinkStats {
        self.sink.stats()
    }

    pub fn active_format(&self) -> Option<AudioFormat> {
        self.active_format.lock().clone()
    }
}

#[derive(Clone, Copy, Debug)]
struct PendingLegacyWave {
    timestamp: u16,
    format_no: u16,
    block_no: u8,
    initial_data: [u8; 4],
    total_data_len: usize,
}

/// Pure-Rust `rdpsnd` [`SvcProcessor`] + [`SvcClientProcessor`] implementing MS-RDPEA.
#[derive(Debug)]
pub struct PawshRdpsndProcessor {
    shared: Arc<RdpAudioShared>,
    negotiated_formats: Vec<AudioFormat>,
    pending_wave: Option<PendingLegacyWave>,
}

impl_as_any!(PawshRdpsndProcessor);

impl PawshRdpsndProcessor {
    pub fn new(shared: Arc<RdpAudioShared>) -> Self {
        Self {
            shared,
            negotiated_formats: Vec::new(),
            pending_wave: None,
        }
    }

    fn dispatch_pcm(
        &mut self,
        timestamp: u16,
        format_no: u16,
        block_no: u8,
        audio_timestamp: Option<u32>,
        samples: Vec<u8>,
    ) -> SvcMessage {
        if let Some(fmt) = self.negotiated_formats.get(usize::from(format_no)).cloned() {
            if let Err(err) = fmt.validate_pcm_payload(&samples) {
                tracing::warn!(error = %err, format_no, "dropping invalid RDPSND PCM frame");
            } else {
                *self.shared.active_format.lock() = Some(fmt.clone());
                self.shared.sink.write_pcm(PcmAudioFrame {
                    format: fmt,
                    timestamp_ms: timestamp,
                    audio_timestamp_ms: audio_timestamp,
                    block_no,
                    samples,
                });
            }
        } else {
            tracing::warn!(
                format_no,
                "RDPSND wave referenced unnegotiated format index"
            );
        }

        // Always confirm wave promptly so the remote server audio clock stays paced.
        SvcMessage::from(
            RdpsndPdu::WaveConfirm {
                timestamp,
                confirmed_block_no: block_no,
            }
            .encode(),
        )
    }
}

impl SvcProcessor for PawshRdpsndProcessor {
    fn channel_name(&self) -> ChannelName {
        RDPSND_CHANNEL_NAME
    }

    fn compression_condition(&self) -> CompressionCondition {
        CompressionCondition::Never
    }

    fn channel_options(&self) -> ChannelOptions {
        ChannelOptions::INITIALIZED | ChannelOptions::ENCRYPT_RDP
    }

    fn max_message_size(&self) -> Option<usize> {
        Some(MAX_RDPSND_MESSAGE_BYTES)
    }

    fn process(&mut self, payload: &[u8]) -> PduResult<Vec<SvcMessage>> {
        // Handle legacy two-PDU `SNDC_WAVE` followed immediately by raw `WaveData` PDU.
        if let Some(pending) = self.pending_wave.take() {
            if payload.len() < 4 {
                return Err(pdu_other_err!(
                    "rdpsnd wave data",
                    "legacy WaveData PDU shorter than 4-byte padding header"
                ));
            }
            let max_copy = payload
                .len()
                .min(pending.total_data_len.max(4))
                .min(MAX_RDPSND_PCM_FRAME_BYTES);
            let mut pcm = Vec::with_capacity(max_copy);
            pcm.extend_from_slice(&pending.initial_data);
            if max_copy > 4 {
                pcm.extend_from_slice(&payload[4..max_copy]);
            }
            let confirm = self.dispatch_pcm(
                pending.timestamp,
                pending.format_no,
                pending.block_no,
                None,
                pcm,
            );
            return Ok(vec![confirm]);
        }

        let pdu = RdpsndPdu::decode(payload)
            .map_err(|err| pdu_other_err!("rdpsnd decode", source: err))?;

        match pdu {
            RdpsndPdu::Formats {
                version,
                formats,
                last_block_confirmed,
                ..
            } => {
                self.negotiated_formats = formats
                    .into_iter()
                    .filter(AudioFormat::is_supported_pcm)
                    .collect();
                let negotiated_ver = version.min(CLIENT_RDPSND_VERSION);
                self.shared
                    .negotiated_version
                    .store(negotiated_ver, Ordering::Release);
                self.shared
                    .ready
                    .store(!self.negotiated_formats.is_empty(), Ordering::Release);

                let (vol_l, vol_r) = self.shared.sink.volume();
                let packed_vol = u32::from(vol_l) | (u32::from(vol_r) << 16);
                let reply = RdpsndPdu::Formats {
                    flags: TSSNDCAPS_ALIVE | TSSNDCAPS_VOLUME,
                    volume: packed_vol,
                    pitch: 0,
                    dgram_port: 0,
                    last_block_confirmed,
                    version: negotiated_ver,
                    formats: self.negotiated_formats.clone(),
                }
                .encode();

                let mut out = vec![SvcMessage::from(reply)];
                if negotiated_ver >= 6 {
                    out.push(SvcMessage::from(
                        RdpsndPdu::QualityMode {
                            mode: QUALITY_MODE_HIGH,
                        }
                        .encode(),
                    ));
                }
                Ok(out)
            }
            RdpsndPdu::Training {
                timestamp,
                pack_size,
            } => Ok(vec![SvcMessage::from(
                RdpsndPdu::Training {
                    timestamp,
                    pack_size,
                }
                .encode(),
            )]),
            RdpsndPdu::WaveInfo {
                timestamp,
                format_no,
                block_no,
                initial_data,
                total_data_len,
            } => {
                if total_data_len > MAX_RDPSND_PCM_FRAME_BYTES {
                    return Err(pdu_other_err!(
                        "rdpsnd wave",
                        "wave frame exceeds maximum PCM frame limit"
                    ));
                }
                self.pending_wave = Some(PendingLegacyWave {
                    timestamp,
                    format_no,
                    block_no,
                    initial_data,
                    total_data_len,
                });
                Ok(Vec::new())
            }
            RdpsndPdu::Wave2 {
                timestamp,
                format_no,
                block_no,
                audio_timestamp,
                data,
            } => {
                let confirm =
                    self.dispatch_pcm(timestamp, format_no, block_no, Some(audio_timestamp), data);
                Ok(vec![confirm])
            }
            RdpsndPdu::SetVolume { left, right } => {
                self.shared.sink.set_volume(left, right);
                Ok(Vec::new())
            }
            RdpsndPdu::Close => {
                self.pending_wave = None;
                self.shared.sink.close();
                Ok(Vec::new())
            }
            RdpsndPdu::WaveConfirm { .. } | RdpsndPdu::QualityMode { .. } => Ok(Vec::new()),
        }
    }
}

impl SvcClientProcessor for PawshRdpsndProcessor {}

fn read_u16_le(data: &[u8], offset: usize) -> Result<u16, RdpsndError> {
    let slice = data
        .get(offset..offset + 2)
        .ok_or(RdpsndError::Truncated("u16"))?;
    let mut b = [0u8; 2];
    b.copy_from_slice(slice);
    Ok(u16::from_le_bytes(b))
}

fn read_u32_le(data: &[u8], offset: usize) -> Result<u32, RdpsndError> {
    let slice = data
        .get(offset..offset + 4)
        .ok_or(RdpsndError::Truncated("u32"))?;
    let mut b = [0u8; 4];
    b.copy_from_slice(slice);
    Ok(u32::from_le_bytes(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rdpsnd_pdu_codec_roundtrips_all_core_messages() {
        let formats = RdpsndPdu::Formats {
            flags: TSSNDCAPS_ALIVE | TSSNDCAPS_VOLUME,
            volume: 0xFFFF_FFFF,
            pitch: 0,
            dgram_port: 0,
            last_block_confirmed: 3,
            version: 8,
            formats: vec![
                AudioFormat::pcm_44100_stereo_16bit(),
                AudioFormat::pcm_48000_stereo_16bit(),
            ],
        };
        assert_eq!(RdpsndPdu::decode(&formats.encode()).unwrap(), formats);

        let training = RdpsndPdu::Training {
            timestamp: 1234,
            pack_size: 512,
        };
        assert_eq!(RdpsndPdu::decode(&training.encode()).unwrap(), training);

        let wave2 = RdpsndPdu::Wave2 {
            timestamp: 500,
            format_no: 0,
            block_no: 7,
            audio_timestamp: 99_000,
            data: vec![1, 2, 3, 4, 5, 6, 7, 8],
        };
        assert_eq!(RdpsndPdu::decode(&wave2.encode()).unwrap(), wave2);

        let confirm = RdpsndPdu::WaveConfirm {
            timestamp: 500,
            confirmed_block_no: 7,
        };
        assert_eq!(RdpsndPdu::decode(&confirm.encode()).unwrap(), confirm);

        let vol = RdpsndPdu::SetVolume {
            left: 0x8000,
            right: 0x4000,
        };
        assert_eq!(RdpsndPdu::decode(&vol.encode()).unwrap(), vol);

        assert_eq!(
            RdpsndPdu::decode(&RdpsndPdu::Close.encode()).unwrap(),
            RdpsndPdu::Close
        );
    }

    #[test]
    fn rdpsnd_negotiates_pcm_streams_wave_and_wave2_scales_volume_and_honors_mute() {
        let sink = Arc::new(BufferedAudioSink::default());
        let shared = Arc::new(RdpAudioShared::new(Arc::clone(&sink) as Arc<dyn AudioSink>));
        let mut proc = PawshRdpsndProcessor::new(Arc::clone(&shared));
        assert_eq!(proc.channel_name().as_str(), Some("rdpsnd"));

        // Offer 1 non-PCM codec (MP3 tag 0x0055) + 1 valid 16-bit stereo PCM format.
        let non_pcm = AudioFormat {
            format_tag: 0x0055,
            channels: 2,
            samples_per_sec: 44_100,
            avg_bytes_per_sec: 16_000,
            block_align: 1,
            bits_per_sample: 0,
            extra_data: Vec::new(),
        };
        let pcm = AudioFormat::pcm_48000_stereo_16bit();
        let srv_formats = RdpsndPdu::Formats {
            flags: 0,
            volume: 0,
            pitch: 0,
            dgram_port: 0,
            last_block_confirmed: 0,
            version: 8,
            formats: vec![non_pcm, pcm.clone()],
        };
        let replies = proc
            .process(&srv_formats.encode())
            .expect("process formats");
        assert_eq!(replies.len(), 2); // Formats + QualityMode
        assert!(shared.is_ready());
        assert_eq!(shared.negotiated_version(), 8);

        let client_fmts = RdpsndPdu::decode(&replies[0].encode_unframed_pdu().unwrap()).unwrap();
        match client_fmts {
            RdpsndPdu::Formats { formats, .. } => {
                assert_eq!(formats, vec![pcm]);
            }
            other => panic!("expected Formats, got {other:?}"),
        }

        // Training echo.
        let tr = RdpsndPdu::Training {
            timestamp: 77,
            pack_size: 1024,
        };
        let tr_replies = proc.process(&tr.encode()).expect("training");
        assert_eq!(
            RdpsndPdu::decode(&tr_replies[0].encode_unframed_pdu().unwrap()).unwrap(),
            tr
        );

        // Set volume to ~50% left, 0% right.
        let _ = proc
            .process(
                &RdpsndPdu::SetVolume {
                    left: 0x8000,
                    right: 0,
                }
                .encode(),
            )
            .expect("set volume");

        // Send Wave2 with 1 stereo 16-bit sample: L=10000, R=20000.
        let mut raw_pcm = Vec::new();
        raw_pcm.extend_from_slice(&10_000i16.to_le_bytes());
        raw_pcm.extend_from_slice(&20_000i16.to_le_bytes());
        let w2_replies = proc
            .process(
                &RdpsndPdu::Wave2 {
                    timestamp: 100,
                    format_no: 0,
                    block_no: 1,
                    audio_timestamp: 5000,
                    data: raw_pcm,
                }
                .encode(),
            )
            .expect("wave2");
        assert_eq!(
            RdpsndPdu::decode(&w2_replies[0].encode_unframed_pdu().unwrap()).unwrap(),
            RdpsndPdu::WaveConfirm {
                timestamp: 100,
                confirmed_block_no: 1,
            }
        );
        let frames = sink.drain_frames();
        assert_eq!(frames.len(), 1);
        let l_out = i16::from_le_bytes([frames[0].samples[0], frames[0].samples[1]]);
        let r_out = i16::from_le_bytes([frames[0].samples[2], frames[0].samples[3]]);
        assert!(
            (4999..=5001).contains(&l_out),
            "expected ~5000, got {l_out}"
        );
        assert_eq!(r_out, 0);

        // Legacy 2-PDU SNDC_WAVE + WaveData when muted: confirms wave without queueing audio.
        shared.set_muted(true);
        assert!(shared.is_muted());
        let wave_info = RdpsndPdu::WaveInfo {
            timestamp: 200,
            format_no: 0,
            block_no: 2,
            initial_data: [10, 0, 20, 0],
            total_data_len: 8,
        };
        assert!(proc.process(&wave_info.encode()).unwrap().is_empty());
        let legacy_data = [0, 0, 0, 0, 30, 0, 40, 0];
        let legacy_confirm = proc.process(&legacy_data).expect("legacy wave data");
        assert_eq!(
            RdpsndPdu::decode(&legacy_confirm[0].encode_unframed_pdu().unwrap()).unwrap(),
            RdpsndPdu::WaveConfirm {
                timestamp: 200,
                confirmed_block_no: 2,
            }
        );
        assert_eq!(sink.drain_frames(), Vec::new());
        let stats = shared.stats();
        assert_eq!(stats.frames_received, 2);
        assert_eq!(stats.frames_played, 1);
        assert_eq!(stats.frames_muted, 1);

        // Close resets sink cleanly.
        assert!(proc.process(&RdpsndPdu::Close.encode()).unwrap().is_empty());
    }

    #[test]
    fn rejects_unaligned_and_oversized_pcm_frames() {
        let fmt = AudioFormat::pcm_44100_stereo_16bit();
        assert!(fmt.validate_pcm_payload(&[0u8; 3]).is_err());
        fmt.validate_pcm_payload(&[0u8; 4]).unwrap();
        let huge = vec![0u8; MAX_RDPSND_PCM_FRAME_BYTES + 4];
        assert!(matches!(
            fmt.validate_pcm_payload(&huge),
            Err(RdpsndError::FrameTooLarge { .. })
        ));
    }
}
