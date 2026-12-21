//! Synchronized state & UI messages for `pawsh.minimap`.

use crate::config::MinimapConfig;
use pawsh_core::{ScrollbarMode, SessionId};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

/// Private UI messages dispatched via `HostAction::PluginMessage` to `MinimapUiPlugin`.
#[derive(Clone, Copy, Debug)]
pub enum MinimapMessage {
    SetMode(ScrollbarMode),
    SetWidth(f32),
    SetOpacity(f32),
    SetReserveSpace(bool),
    SetShowSearchMarkers(bool),
    ResetDefaults,
}

/// Shared synchronized state owned by `MinimapPlugin` and `MinimapUiPlugin`.
#[derive(Default)]
pub struct MinimapState {
    pub active: bool,
    pub config: MinimapConfig,
    /// Per-session drag state flags shared with [`crate::element::MinimapElement`].
    pub drag_flags: HashMap<SessionId, Arc<AtomicBool>>,
}

impl MinimapState {
    pub fn drag_flag_for(&mut self, session_id: SessionId) -> Arc<AtomicBool> {
        Arc::clone(
            self.drag_flags
                .entry(session_id)
                .or_insert_with(|| Arc::new(AtomicBool::new(false))),
        )
    }

    pub fn forget_session(&mut self, session_id: SessionId) {
        self.drag_flags.remove(&session_id);
    }

    pub fn toggle_mode(&mut self) -> ScrollbarMode {
        self.config.mode = match self.config.mode {
            ScrollbarMode::Standard => ScrollbarMode::Minimap,
            ScrollbarMode::Minimap => ScrollbarMode::Standard,
        };
        self.config.mode
    }
}
