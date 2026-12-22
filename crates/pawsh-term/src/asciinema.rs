//! Pure-Rust asciinema v2 (`.cast`) JSON-lines encoder and decoder primitives.
//!
//! Implements the asciinema v2 specification:
//! - Line 1: JSON header object (`version: 2`, `width`, `height`, optional `timestamp`,
//!   `duration`, `idle_time_limit`, `command`, `title`, `env`, `theme`).
//! - Subsequent lines: JSON 3-element arrays `[time, code, data]` where `code` is
//!   `"o"` (output), `"i"` (input), `"m"` (marker), or `"r"` (resize `"WxH"`).

use std::collections::BTreeMap;
use std::io::Write;

use pawsh_core::ThemePalette;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Supported asciinema cast format version.
pub const ASCIINEMA_V2_VERSION: u32 = 2;

/// Errors produced when encoding or decoding asciinema v2 (`.cast`) recordings.
#[derive(Debug, Error)]
pub enum AsciinemaError {
    #[error("empty asciinema recording: missing header line")]
    EmptyRecording,
    #[error("unsupported asciinema version {0}: expected version 2")]
    UnsupportedVersion(u32),
    #[error("invalid asciinema header JSON: {0}")]
    InvalidHeader(String),
    #[error("invalid asciinema event at line {line}: {message}")]
    InvalidEvent { line: usize, message: String },
    #[error("invalid event code '{code}' at line {line}")]
    UnknownEventCode { line: usize, code: String },
    #[error("I/O error writing asciinema cast: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid UTF-8 in encoded asciinema cast: {0}")]
    InvalidUtf8(#[from] std::string::FromUtf8Error),
}

/// Optional terminal color theme embedded in an [`AsciinemaHeader`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AsciinemaTheme {
    pub fg: String,
    pub bg: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub palette: Option<String>,
}

impl AsciinemaTheme {
    /// Builds an [`AsciinemaTheme`] (16-color colon-separated ANSI palette) from a [`ThemePalette`].
    pub fn from_palette(palette: &ThemePalette) -> Self {
        let ansi = palette.ansi.as_array();
        let palette_str = ansi
            .iter()
            .map(|c| c.to_hex())
            .collect::<Vec<_>>()
            .join(":");
        Self {
            fg: palette.colors.term_fg.to_hex(),
            bg: palette.colors.term_bg.to_hex(),
            palette: Some(palette_str),
        }
    }
}

/// Line-1 JSON header metadata of an asciinema v2 `.cast` file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AsciinemaHeader {
    pub version: u32,
    pub width: u16,
    pub height: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timestamp: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub idle_time_limit: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub env: Option<BTreeMap<String, String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub theme: Option<AsciinemaTheme>,
}

impl AsciinemaHeader {
    /// Creates a minimal valid asciinema v2 header with the given grid dimensions.
    pub const fn new(width: u16, height: u16) -> Self {
        Self {
            version: ASCIINEMA_V2_VERSION,
            width,
            height,
            timestamp: None,
            duration: None,
            idle_time_limit: None,
            command: None,
            title: None,
            env: None,
            theme: None,
        }
    }
}

/// Event stream type code in asciinema v2 (`"o"`, `"i"`, `"m"`, `"r"`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AsciinemaEventKind {
    /// `"o"` — Terminal output bytes written to stdout/PTY.
    Output,
    /// `"i"` — User input bytes written to stdin/PTY.
    Input,
    /// `"m"` — Named timeline marker.
    Marker,
    /// `"r"` — Terminal resize formatted as `"{cols}x{rows}"`.
    Resize,
}

impl AsciinemaEventKind {
    #[inline]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Output => "o",
            Self::Input => "i",
            Self::Marker => "m",
            Self::Resize => "r",
        }
    }

    #[inline]
    pub fn from_code(code: &str) -> Option<Self> {
        match code {
            "o" => Some(Self::Output),
            "i" => Some(Self::Input),
            "m" => Some(Self::Marker),
            "r" => Some(Self::Resize),
            _ => None,
        }
    }
}

/// Single timed event entry in an asciinema v2 recording.
#[derive(Clone, Debug, PartialEq)]
pub struct AsciinemaEvent {
    /// Elapsed seconds from start of recording (`>= 0.0`).
    pub time: f64,
    pub kind: AsciinemaEventKind,
    pub data: String,
}

impl AsciinemaEvent {
    pub fn output(time: f64, data: impl Into<String>) -> Self {
        Self {
            time: sanitize_time(time),
            kind: AsciinemaEventKind::Output,
            data: data.into(),
        }
    }

    pub fn output_bytes(time: f64, bytes: &[u8]) -> Self {
        Self::output(time, String::from_utf8_lossy(bytes).into_owned())
    }

    pub fn input(time: f64, data: impl Into<String>) -> Self {
        Self {
            time: sanitize_time(time),
            kind: AsciinemaEventKind::Input,
            data: data.into(),
        }
    }

    pub fn marker(time: f64, label: impl Into<String>) -> Self {
        Self {
            time: sanitize_time(time),
            kind: AsciinemaEventKind::Marker,
            data: label.into(),
        }
    }

    pub fn resize(time: f64, cols: u16, rows: u16) -> Self {
        Self {
            time: sanitize_time(time),
            kind: AsciinemaEventKind::Resize,
            data: format!("{cols}x{rows}"),
        }
    }
}

#[inline]
fn sanitize_time(t: f64) -> f64 {
    if t.is_finite() && t > 0.0 { t } else { 0.0 }
}

/// Complete decoded asciinema v2 recording in memory.
#[derive(Clone, Debug, PartialEq)]
pub struct AsciinemaRecording {
    pub header: AsciinemaHeader,
    pub events: Vec<AsciinemaEvent>,
}

impl AsciinemaRecording {
    pub fn new(header: AsciinemaHeader) -> Self {
        Self {
            header,
            events: Vec::new(),
        }
    }

    /// Returns the total recording duration in seconds (from header or last event timestamp).
    pub fn duration_secs(&self) -> f64 {
        self.events
            .last()
            .map(|e| e.time)
            .or(self.header.duration)
            .unwrap_or(0.0)
    }
}

/// Streaming asciinema v2 JSON-lines writer with optional idle-time clamping.
pub struct AsciinemaWriter<W: Write> {
    writer: W,
    idle_time_limit: Option<f64>,
    last_raw_time: f64,
    last_emitted_time: f64,
    event_count: u64,
}

impl<W: Write> AsciinemaWriter<W> {
    /// Writes `header` as line 1 of the `.cast` stream and returns a streaming writer.
    pub fn create(mut writer: W, mut header: AsciinemaHeader) -> Result<Self, AsciinemaError> {
        if header.version != ASCIINEMA_V2_VERSION {
            return Err(AsciinemaError::UnsupportedVersion(header.version));
        }
        let idle_time_limit = header
            .idle_time_limit
            .filter(|&limit| limit.is_finite() && limit > 0.0);
        header.idle_time_limit = idle_time_limit;

        let line = serde_json::to_string(&header)
            .map_err(|e| AsciinemaError::InvalidHeader(e.to_string()))?;
        writer.write_all(line.as_bytes())?;
        writer.write_all(b"\n")?;

        Ok(Self {
            writer,
            idle_time_limit,
            last_raw_time: 0.0,
            last_emitted_time: 0.0,
            event_count: 0,
        })
    }

    /// Appends a timed [`AsciinemaEvent`] line, enforcing monotonicity and optional `idle_time_limit`.
    pub fn write_event(&mut self, event: &AsciinemaEvent) -> Result<f64, AsciinemaError> {
        let raw_time = sanitize_time(event.time).max(self.last_raw_time);
        let delta = raw_time - self.last_raw_time;
        let clamped_delta = match self.idle_time_limit {
            Some(limit) if self.event_count > 0 => delta.min(limit),
            _ => delta,
        };
        let emitted_time = self.last_emitted_time + clamped_delta;
        self.last_raw_time = raw_time;
        self.last_emitted_time = emitted_time;
        self.event_count = self.event_count.saturating_add(1);

        let adjusted = AsciinemaEvent {
            time: emitted_time,
            kind: event.kind,
            data: event.data.clone(),
        };
        let line = format_event_line(&adjusted)?;
        self.writer.write_all(line.as_bytes())?;
        self.writer.write_all(b"\n")?;
        Ok(emitted_time)
    }

    pub fn write_output_bytes(&mut self, time: f64, bytes: &[u8]) -> Result<f64, AsciinemaError> {
        self.write_event(&AsciinemaEvent::output_bytes(time, bytes))
    }

    pub fn write_input(&mut self, time: f64, data: &str) -> Result<f64, AsciinemaError> {
        self.write_event(&AsciinemaEvent::input(time, data))
    }

    pub fn write_marker(&mut self, time: f64, label: &str) -> Result<f64, AsciinemaError> {
        self.write_event(&AsciinemaEvent::marker(time, label))
    }

    pub fn write_resize(&mut self, time: f64, cols: u16, rows: u16) -> Result<f64, AsciinemaError> {
        self.write_event(&AsciinemaEvent::resize(time, cols, rows))
    }

    pub fn event_count(&self) -> u64 {
        self.event_count
    }

    pub fn elapsed_emitted_secs(&self) -> f64 {
        self.last_emitted_time
    }

    pub fn flush(&mut self) -> Result<(), AsciinemaError> {
        self.writer.flush()?;
        Ok(())
    }

    pub fn into_inner(self) -> W {
        self.writer
    }
}

/// Serializes a single [`AsciinemaEvent`] to its JSON-line representation `[time, code, data]`.
pub fn format_event_line(event: &AsciinemaEvent) -> Result<String, AsciinemaError> {
    // Round elapsed time to microsecond precision for clean, compact `.cast` files.
    let rounded_time = (sanitize_time(event.time) * 1_000_000.0).round() / 1_000_000.0;
    let tuple = (rounded_time, event.kind.code(), event.data.as_str());
    serde_json::to_string(&tuple).map_err(|e| AsciinemaError::InvalidEvent {
        line: 0,
        message: e.to_string(),
    })
}

/// Parses line 1 of an asciinema v2 `.cast` file into an [`AsciinemaHeader`].
pub fn parse_header_line(line: &str) -> Result<AsciinemaHeader, AsciinemaError> {
    let header: AsciinemaHeader =
        serde_json::from_str(line).map_err(|e| AsciinemaError::InvalidHeader(e.to_string()))?;
    if header.version != ASCIINEMA_V2_VERSION {
        return Err(AsciinemaError::UnsupportedVersion(header.version));
    }
    Ok(header)
}

/// Parses a single JSON-line event array `[time, code, data]` (1-based `line_number` for errors).
pub fn parse_event_line(line: &str, line_number: usize) -> Result<AsciinemaEvent, AsciinemaError> {
    let (time, code, data): (f64, String, String) =
        serde_json::from_str(line).map_err(|e| AsciinemaError::InvalidEvent {
            line: line_number,
            message: e.to_string(),
        })?;
    if !time.is_finite() || time < 0.0 {
        return Err(AsciinemaError::InvalidEvent {
            line: line_number,
            message: format!("invalid negative or non-finite timestamp: {time}"),
        });
    }
    let kind = AsciinemaEventKind::from_code(&code).ok_or(AsciinemaError::UnknownEventCode {
        line: line_number,
        code,
    })?;
    Ok(AsciinemaEvent { time, kind, data })
}

/// Encodes an [`AsciinemaRecording`] into an asciinema v2 JSON-lines string.
pub fn encode_cast(recording: &AsciinemaRecording) -> Result<String, AsciinemaError> {
    let mut buf = Vec::with_capacity(256 + recording.events.len() * 32);
    let mut writer = AsciinemaWriter::create(&mut buf, recording.header.clone())?;
    for ev in &recording.events {
        writer.write_event(ev)?;
    }
    writer.flush()?;
    String::from_utf8(buf).map_err(AsciinemaError::InvalidUtf8)
}

/// Decodes an asciinema v2 JSON-lines `.cast` string into an [`AsciinemaRecording`].
pub fn decode_cast(input: &str) -> Result<AsciinemaRecording, AsciinemaError> {
    let mut lines = input.lines().enumerate();
    let header_line = loop {
        match lines.next() {
            Some((_, line)) if line.trim().is_empty() => {}
            Some((_, line)) => break line,
            None => return Err(AsciinemaError::EmptyRecording),
        }
    };
    let header = parse_header_line(header_line)?;
    let mut events = Vec::new();
    for (idx, line) in lines {
        if line.trim().is_empty() {
            continue;
        }
        events.push(parse_event_line(line, idx + 1)?);
    }
    Ok(AsciinemaRecording { header, events })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asciinema_v2_roundtrips_all_event_types_and_theme() {
        let mut header = AsciinemaHeader::new(100, 30);
        header.timestamp = Some(1_700_000_000);
        header.title = Some("Deploy Demo".to_string());
        header.theme = Some(AsciinemaTheme::from_palette(&ThemePalette::core_default()));

        let mut rec = AsciinemaRecording::new(header);
        rec.events.push(AsciinemaEvent::output(0.125, "$ ls\r\n"));
        rec.events.push(AsciinemaEvent::output(
            0.25,
            "\x1b[32mCargo.toml\x1b[0m\r\n",
        ));
        rec.events.push(AsciinemaEvent::input(0.5, "ls\r"));
        rec.events.push(AsciinemaEvent::marker(1.0, "checkpoint"));
        rec.events.push(AsciinemaEvent::resize(1.5, 120, 40));

        let encoded = encode_cast(&rec).expect("encode cast");
        let decoded = decode_cast(&encoded).expect("decode cast");
        assert_eq!(decoded.header, rec.header);
        assert_eq!(decoded.events, rec.events);
        assert!((decoded.duration_secs() - 1.5).abs() < 1e-6);
    }

    #[test]
    fn writer_enforces_idle_time_limit_and_rejects_invalid_versions() {
        let mut bad = AsciinemaHeader::new(80, 24);
        bad.version = 1;
        assert!(matches!(
            AsciinemaWriter::create(Vec::new(), bad),
            Err(AsciinemaError::UnsupportedVersion(1))
        ));

        let mut header = AsciinemaHeader::new(80, 24);
        header.idle_time_limit = Some(2.0);
        let mut writer = AsciinemaWriter::create(Vec::new(), header).unwrap();
        let t1 = writer.write_output_bytes(0.5, b"first\r\n").unwrap();
        let t2 = writer.write_output_bytes(10.5, b"after idle\r\n").unwrap();
        assert!((t1 - 0.5).abs() < 1e-6);
        assert!((t2 - 2.5).abs() < 1e-6);

        let text = String::from_utf8(writer.into_inner()).unwrap();
        let parsed = decode_cast(&text).unwrap();
        assert_eq!(parsed.events.len(), 2);
        assert!((parsed.events[1].time - 2.5).abs() < 1e-6);
    }

    #[test]
    fn decoder_rejects_malformed_inputs_cleanly() {
        assert!(matches!(
            decode_cast(""),
            Err(AsciinemaError::EmptyRecording)
        ));
        assert!(matches!(
            decode_cast(r#"{"version":3,"width":80,"height":24}"#),
            Err(AsciinemaError::UnsupportedVersion(3))
        ));
        assert!(matches!(
            decode_cast("{\"version\":2,\"width\":80,\"height\":24}\n[0.5,\"x\",\"bad\"]\n"),
            Err(AsciinemaError::UnknownEventCode { line: 2, .. })
        ));
    }
}
