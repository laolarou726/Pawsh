use pawsh_core::{
    SelectionPoint, TerminalInputEvent, TerminalModeFlags, TerminalSelection, TerminalSize,
    TerminalSnapshot,
};

/// VT/ANSI terminal state machine wrapping `alacritty_terminal::Term` and `vte::ansi::Processor`.
///
/// Phase 2 (`term-engine`) implements full VT/ANSI processing, scrollback, text selection,
/// input sequence encoding, and snapshot extraction behind this API surface.
pub struct TerminalEngine {
    size: TerminalSize,
    scrollback_lines: usize,
    snapshot: TerminalSnapshot,
    title: Option<String>,
    selection: Option<TerminalSelection>,
    generation: u64,
}

impl TerminalEngine {
    /// Creates a new terminal engine with the specified initial grid size and scrollback capacity.
    pub fn new(size: TerminalSize, scrollback_lines: usize) -> Self {
        Self {
            size,
            scrollback_lines,
            snapshot: TerminalSnapshot::blank(size),
            title: None,
            selection: None,
            generation: 0,
        }
    }

    /// Feeds raw VT/ANSI output bytes from a PTY or SSH stream into the terminal parser.
    pub fn process_bytes(&mut self, bytes: &[u8]) {
        if !bytes.is_empty() {
            self.generation = self.generation.saturating_add(1);
            self.snapshot.generation = self.generation;
        }
    }

    /// Resizes the terminal grid and reflows/adjusts visible content.
    pub fn resize(&mut self, size: TerminalSize) {
        self.size = size;
        self.generation = self.generation.saturating_add(1);
        let mut next = TerminalSnapshot::blank(size);
        next.generation = self.generation;
        next.title = self.title.clone();
        self.snapshot = next;
    }

    pub fn size(&self) -> TerminalSize {
        self.size
    }

    pub fn scrollback_capacity(&self) -> usize {
        self.scrollback_lines
    }

    /// Extracts an immutable [`TerminalSnapshot`] ready for GPUI rendering.
    pub fn snapshot(&self) -> TerminalSnapshot {
        let mut snap = self.snapshot.clone();
        snap.selection = self.selection;
        snap.title = self.title.clone();
        snap.generation = self.generation;
        snap
    }

    /// Scrolls the viewport by `delta_lines` (positive scrolls up into history, negative down).
    pub fn scroll_display(&mut self, _delta_lines: i32) {
        self.generation = self.generation.saturating_add(1);
    }

    /// Resets viewport scrollback offset back to the live bottom line.
    pub fn scroll_to_bottom(&mut self) {
        self.snapshot.display_offset = 0;
        self.generation = self.generation.saturating_add(1);
    }

    /// Begins a new text selection at `point`.
    pub fn start_selection(&mut self, point: SelectionPoint, block: bool) {
        self.selection = Some(TerminalSelection {
            start: point,
            end: point,
            block,
        });
        self.generation = self.generation.saturating_add(1);
    }

    /// Extends the active text selection endpoint.
    pub fn update_selection(&mut self, point: SelectionPoint) {
        if let Some(sel) = &mut self.selection {
            sel.end = point;
            self.generation = self.generation.saturating_add(1);
        }
    }

    /// Clears the active text selection.
    pub fn clear_selection(&mut self) {
        if self.selection.take().is_some() {
            self.generation = self.generation.saturating_add(1);
        }
    }

    /// Returns the currently selected text, if any.
    pub fn selected_text(&self) -> Option<String> {
        None
    }

    /// Encodes a structured [`TerminalInputEvent`] into VT/xterm wire bytes for the active modes.
    pub fn encode_input(&self, event: &TerminalInputEvent) -> Vec<u8> {
        match event {
            TerminalInputEvent::Text(s) => s.as_bytes().to_vec(),
            TerminalInputEvent::Paste(s) => s.as_bytes().to_vec(),
            TerminalInputEvent::RawBytes(b) => b.clone(),
            _ => Vec::new(),
        }
    }

    pub fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }

    pub fn mode_flags(&self) -> TerminalModeFlags {
        self.snapshot.mode
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engine_resize_updates_snapshot_dimensions() {
        let mut engine = TerminalEngine::new(TerminalSize::new(80, 24), 10_000);
        assert_eq!(engine.snapshot().cells.len(), 80 * 24);
        engine.resize(TerminalSize::new(120, 40));
        let snap = engine.snapshot();
        assert_eq!(snap.size, TerminalSize::new(120, 40));
        assert_eq!(snap.cells.len(), 120 * 40);
        assert!(snap.generation > 0);
    }
}
