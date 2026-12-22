//! Pure-Rust Asciinema v2 (`.cast`) replay engine and recent recordings browser.
//!
//! Feeds decoded `.cast` frames progressively into a dedicated [`pawsh_term::TerminalEngine`]
//! (respecting header `width` × `height` and dynamic `"r"` resize events), with Play/Pause,
//! deterministic Seek scrubbing (forward incremental feed, backward clean reset + replay),
//! Speed Control (`0.5x`, `1x`, `1.5x`, `2x`, `4x`), timeline markers, and duration formatting.

use pawsh_core::{TerminalSize, TerminalSnapshot, ThemePalette};
use pawsh_term::{
    AsciinemaError, AsciinemaEventKind, AsciinemaRecording, ExportFormat, ExportOptions,
    ExportScope, TerminalEngine, decode_cast, export_engine_transcript, parse_header_line,
};
use std::fs::{self, File};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::UNIX_EPOCH;

/// Scrollback retained inside the isolated replay viewer [`TerminalEngine`].
const REPLAY_SCROLLBACK_LINES: usize = 2_000;

/// Supported replay playback speed presets (`0.5x`, `1x`, `1.5x`, `2x`, `4x`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ReplaySpeed {
    Half,
    #[default]
    Normal,
    OnePointFive,
    Double,
    Quad,
}

impl ReplaySpeed {
    pub const ALL: [Self; 5] = [
        Self::Half,
        Self::Normal,
        Self::OnePointFive,
        Self::Double,
        Self::Quad,
    ];

    #[inline]
    pub const fn factor(self) -> f64 {
        match self {
            Self::Half => 0.5,
            Self::Normal => 1.0,
            Self::OnePointFive => 1.5,
            Self::Double => 2.0,
            Self::Quad => 4.0,
        }
    }

    #[inline]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Half => "0.5x",
            Self::Normal => "1x",
            Self::OnePointFive => "1.5x",
            Self::Double => "2x",
            Self::Quad => "4x",
        }
    }
}

/// Named timeline marker extracted from `"m"` events in a `.cast` file.
#[derive(Clone, Debug, PartialEq)]
pub struct ReplayMarker {
    pub time_secs: f64,
    pub label: String,
}

/// Metadata entry displayed in the Replay Viewer's Recent Recordings browser.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordingFileEntry {
    pub path: PathBuf,
    pub file_name: String,
    pub title: Option<String>,
    pub width: u16,
    pub height: u16,
    pub file_size_bytes: u64,
    pub modified_unix_secs: u64,
}

/// Scans `dir` for `.cast` files sorted newest-first, reading only line 1 of each file for
/// instant header metadata without loading full recordings into memory.
pub fn discover_recent_recordings(dir: &Path, limit: usize) -> Vec<RecordingFileEntry> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let is_cast = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("cast"));
        if !is_cast {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let modified_unix_secs = meta
            .modified()
            .ok()
            .and_then(|m| m.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs());
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("recording.cast")
            .to_string();

        let (title, width, height) = read_cast_header_summary(&path).unwrap_or((None, 80, 24));
        out.push(RecordingFileEntry {
            path,
            file_name,
            title,
            width,
            height,
            file_size_bytes: meta.len(),
            modified_unix_secs,
        });
    }
    out.sort_by(|a, b| {
        b.modified_unix_secs
            .cmp(&a.modified_unix_secs)
            .then_with(|| b.file_name.cmp(&a.file_name))
    });
    out.truncate(limit.max(1));
    out
}

fn read_cast_header_summary(path: &Path) -> Option<(Option<String>, u16, u16)> {
    let file = File::open(path).ok()?;
    let mut reader = BufReader::new(file);
    let mut line = String::new();
    loop {
        line.clear();
        let n = reader.read_line(&mut line).ok()?;
        if n == 0 {
            return None;
        }
        if !line.trim().is_empty() {
            break;
        }
    }
    let header = parse_header_line(line.trim()).ok()?;
    Some((header.title, header.width, header.height))
}

/// Interactive state machine replaying an [`AsciinemaRecording`] inside an isolated
/// [`TerminalEngine`].
pub struct ReplayPlayer {
    source_path: Option<PathBuf>,
    recording: AsciinemaRecording,
    engine: TerminalEngine,
    next_event_idx: usize,
    current_time: f64,
    total_duration: f64,
    playing: bool,
    speed: ReplaySpeed,
    markers: Vec<ReplayMarker>,
    snapshot: Arc<TerminalSnapshot>,
}

impl ReplayPlayer {
    /// Decodes a `.cast` file from disk and initializes the isolated replay [`TerminalEngine`].
    pub fn from_file(path: &Path) -> Result<Self, AsciinemaError> {
        let raw = fs::read_to_string(path)?;
        let mut player = Self::from_cast_str(&raw)?;
        player.source_path = Some(path.to_path_buf());
        Ok(player)
    }

    /// Decodes an asciinema v2 `.cast` string and initializes the replay engine.
    pub fn from_cast_str(cast_str: &str) -> Result<Self, AsciinemaError> {
        let recording = decode_cast(cast_str)?;
        Ok(Self::from_recording(recording, None))
    }

    /// Builds a replay player directly from a decoded [`AsciinemaRecording`].
    pub fn from_recording(recording: AsciinemaRecording, source_path: Option<PathBuf>) -> Self {
        let initial_size = TerminalSize::new(
            recording.header.width.max(2),
            recording.header.height.max(1),
        );
        let mut engine = TerminalEngine::new(initial_size, REPLAY_SCROLLBACK_LINES);
        let total_duration = recording.duration_secs().max(0.0);
        let markers: Vec<ReplayMarker> = recording
            .events
            .iter()
            .filter(|ev| ev.kind == AsciinemaEventKind::Marker)
            .map(|ev| ReplayMarker {
                time_secs: ev.time,
                label: ev.data.clone(),
            })
            .collect();

        // Apply any zero-timestamp initial events immediately so frame 0 isn't blank if t=0 output exists.
        let mut next_event_idx = 0;
        while let Some(ev) = recording.events.get(next_event_idx) {
            if ev.time <= 0.0 {
                apply_cast_event(&mut engine, ev.kind, &ev.data);
                next_event_idx += 1;
            } else {
                break;
            }
        }
        let snapshot = engine.sync_snapshot();

        Self {
            source_path,
            recording,
            engine,
            next_event_idx,
            current_time: 0.0,
            total_duration,
            playing: false,
            speed: ReplaySpeed::Normal,
            markers,
            snapshot,
        }
    }

    #[inline]
    pub fn source_path(&self) -> Option<&Path> {
        self.source_path.as_deref()
    }

    #[inline]
    pub fn recording(&self) -> &AsciinemaRecording {
        &self.recording
    }

    #[inline]
    pub fn is_playing(&self) -> bool {
        self.playing
    }

    #[inline]
    pub fn speed(&self) -> ReplaySpeed {
        self.speed
    }

    #[inline]
    pub fn current_time(&self) -> f64 {
        self.current_time
    }

    #[inline]
    pub fn total_duration(&self) -> f64 {
        self.total_duration
    }

    #[inline]
    pub fn current_size(&self) -> TerminalSize {
        self.snapshot.size
    }

    #[inline]
    pub fn applied_event_count(&self) -> usize {
        self.next_event_idx
    }

    #[inline]
    pub fn total_event_count(&self) -> usize {
        self.recording.events.len()
    }

    #[inline]
    pub fn markers(&self) -> &[ReplayMarker] {
        &self.markers
    }

    #[inline]
    pub fn snapshot(&self) -> &Arc<TerminalSnapshot> {
        &self.snapshot
    }

    /// Normalized playback progress in `0.0..=1.0` for seek bar rendering.
    pub fn progress_normalized(&self) -> f32 {
        if self.total_duration <= 1e-6 {
            if self.next_event_idx >= self.recording.events.len() {
                1.0
            } else {
                0.0
            }
        } else {
            #[expect(
                clippy::cast_possible_truncation,
                reason = "normalized playback progress in [0.0, 1.0] fits in f32 precision for UI seek bar rendering"
            )]
            let progress = (self.current_time / self.total_duration).clamp(0.0, 1.0) as f32;
            progress
        }
    }

    pub fn play(&mut self) {
        if self.current_time >= self.total_duration && self.total_duration > 0.0 {
            self.seek(0.0);
        }
        self.playing = true;
    }

    pub fn pause(&mut self) {
        self.playing = false;
    }

    pub fn toggle_play(&mut self) {
        if self.playing {
            self.pause();
        } else {
            self.play();
        }
    }

    pub fn set_speed(&mut self, speed: ReplaySpeed) {
        self.speed = speed;
    }

    /// Resets playback cleanly back to `0.0` seconds (keeping current speed).
    pub fn restart(&mut self) {
        self.seek(0.0);
    }

    /// Advances playback by wall-clock delta `dt_secs` scaled by [`Self::speed`].
    /// Returns `true` if any frame changed or playback reached the end.
    pub fn advance(&mut self, dt_secs: f64) -> bool {
        if !self.playing || !dt_secs.is_finite() || dt_secs <= 0.0 {
            return false;
        }
        let target = (self.current_time + dt_secs * self.speed.factor()).min(self.total_duration);
        let prev_idx = self.next_event_idx;
        self.current_time = target;
        self.feed_events_up_to(target);

        let reached_end = self.current_time >= self.total_duration
            && self.next_event_idx >= self.recording.events.len();
        if reached_end {
            self.playing = false;
        }
        if self.next_event_idx == prev_idx {
            reached_end
        } else {
            self.snapshot = self.engine.sync_snapshot();
            true
        }
    }

    /// Scrubs cleanly to `target_secs` (`0.0..=total_duration`).
    /// Forward seeks feed incrementally; backward seeks recreate the engine at header dimensions
    /// and deterministically replay all events up to `target_secs`.
    pub fn seek(&mut self, target_secs: f64) {
        let clamped = if target_secs.is_finite() {
            target_secs.clamp(0.0, self.total_duration)
        } else {
            0.0
        };

        if clamped < self.current_time {
            let initial_size = TerminalSize::new(
                self.recording.header.width.max(2),
                self.recording.header.height.max(1),
            );
            self.engine = TerminalEngine::new(initial_size, REPLAY_SCROLLBACK_LINES);
            self.next_event_idx = 0;
        }
        self.current_time = clamped;
        self.feed_events_up_to(clamped);
        self.snapshot = self.engine.sync_snapshot();
    }

    /// Scrubs to a normalized seek bar position `ratio` in `0.0..=1.0`.
    pub fn seek_normalized(&mut self, ratio: f32) {
        let clamped = if ratio.is_finite() {
            f64::from(ratio.clamp(0.0, 1.0))
        } else {
            0.0
        };
        self.seek(clamped * self.total_duration);
    }

    /// Exports the current replay engine state via Wave 1 [`export_engine_transcript`].
    pub fn export_current_state(
        &self,
        format: ExportFormat,
        scope: ExportScope,
        palette: &ThemePalette,
    ) -> String {
        let opts = ExportOptions {
            format,
            scope,
            palette: palette.clone(),
            title: self.recording.header.title.clone(),
            trim_trailing_blank_lines: true,
        };
        export_engine_transcript(&self.engine, &opts)
    }

    /// Returns the plain text currently rendered in the replay viewport (useful for tests & inspect).
    pub fn plain_text_viewport(&self) -> String {
        self.engine.export_plain_text(ExportScope::Viewport)
    }

    fn feed_events_up_to(&mut self, target_secs: f64) {
        while let Some(ev) = self.recording.events.get(self.next_event_idx) {
            if ev.time <= target_secs + 1e-9 {
                apply_cast_event(&mut self.engine, ev.kind, &ev.data);
                self.next_event_idx += 1;
            } else {
                break;
            }
        }
    }
}

fn apply_cast_event(engine: &mut TerminalEngine, kind: AsciinemaEventKind, data: &str) {
    match kind {
        AsciinemaEventKind::Output => {
            engine.process_bytes(data.as_bytes());
        }
        AsciinemaEventKind::Resize => {
            if let Some((cols, rows)) = parse_resize_dims(data) {
                engine.resize(TerminalSize::new(cols, rows));
            }
        }
        AsciinemaEventKind::Input | AsciinemaEventKind::Marker => {}
    }
}

/// Parses asciinema `"r"` resize payload formatted as `"{cols}x{rows}"`.
pub fn parse_resize_dims(data: &str) -> Option<(u16, u16)> {
    let (w, h) = data
        .trim()
        .split_once('x')
        .or_else(|| data.trim().split_once('X'))?;
    let cols: u16 = w.trim().parse().ok()?;
    let rows: u16 = h.trim().parse().ok()?;
    if cols >= 2 && rows >= 1 {
        Some((cols, rows))
    } else {
        None
    }
}

/// Formats seconds as `MM:SS` (or `HH:MM:SS` for recordings >= 1 hour).
pub fn format_duration_mmss(secs: f64) -> String {
    let total = if secs.is_finite() && secs > 0.0 {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "secs is checked finite and positive before flooring to whole seconds"
        )]
        let whole_secs = secs.floor() as u64;
        whole_secs
    } else {
        0
    };
    let hours = total / 3600;
    let mins = (total % 3600) / 60;
    let rem_secs = total % 60;
    if hours > 0 {
        format!("{hours:02}:{mins:02}:{rem_secs:02}")
    } else {
        format!("{mins:02}:{rem_secs:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_term::{AsciinemaEvent, AsciinemaHeader, encode_cast};

    fn sample_cast() -> String {
        let mut header = AsciinemaHeader::new(60, 12);
        header.title = Some("Replay Unit Test".to_string());
        let mut rec = AsciinemaRecording::new(header);
        rec.events.push(AsciinemaEvent::output(0.5, "step-1\r\n"));
        rec.events.push(AsciinemaEvent::marker(1.0, "build-start"));
        rec.events.push(AsciinemaEvent::output(1.5, "step-2\r\n"));
        rec.events.push(AsciinemaEvent::resize(2.0, 90, 20));
        rec.events.push(AsciinemaEvent::output(3.0, "step-3\r\n"));
        encode_cast(&rec).expect("encode cast")
    }

    #[test]
    fn replay_player_advances_respects_speed_and_scrubs_forward_and_backward_cleanly() {
        let cast = sample_cast();
        let mut player = ReplayPlayer::from_cast_str(&cast).expect("load player");

        assert_eq!(player.current_size(), TerminalSize::new(60, 12));
        assert!((player.total_duration() - 3.0).abs() < 1e-6);
        assert_eq!(player.markers().len(), 1);
        assert_eq!(player.markers()[0].label, "build-start");
        assert!(!player.is_playing());
        assert_eq!(player.plain_text_viewport(), "");

        // Play at 2x speed: advancing 0.5s wall time advances 1.0s cast time -> step-1 visible.
        player.set_speed(ReplaySpeed::Double);
        player.play();
        assert!(player.advance(0.5));
        assert!((player.current_time() - 1.0).abs() < 1e-6);
        assert!(player.plain_text_viewport().contains("step-1"));
        assert!(!player.plain_text_viewport().contains("step-2"));

        // Advance another 1.5s wall time (= +3.0s cast time) -> clamped at 3.0s, stops automatically.
        assert!(player.advance(1.5));
        assert!(!player.is_playing());
        assert!((player.current_time() - 3.0).abs() < 1e-6);
        assert_eq!(player.current_size(), TerminalSize::new(90, 20));
        let full_vp = player.plain_text_viewport();
        assert!(full_vp.contains("step-1"));
        assert!(full_vp.contains("step-2"));
        assert!(full_vp.contains("step-3"));

        // Scrub backward to 0.5 normalized (= 1.5s): resets size back to 60x12 and excludes step-3!
        player.seek_normalized(0.5);
        assert!((player.current_time() - 1.5).abs() < 1e-6);
        assert_eq!(player.current_size(), TerminalSize::new(60, 12));
        let mid_vp = player.plain_text_viewport();
        assert!(mid_vp.contains("step-1"));
        assert!(mid_vp.contains("step-2"));
        assert!(!mid_vp.contains("step-3"));

        // Scrub backward to 0.0 -> blank initial screen.
        player.restart();
        assert_eq!(player.plain_text_viewport(), "");
        assert_eq!(player.applied_event_count(), 0);
    }

    #[test]
    fn duration_formatter_handles_minutes_and_hours() {
        assert_eq!(format_duration_mmss(0.0), "00:00");
        assert_eq!(format_duration_mmss(65.9), "01:05");
        assert_eq!(format_duration_mmss(3661.0), "01:01:01");
    }
}
