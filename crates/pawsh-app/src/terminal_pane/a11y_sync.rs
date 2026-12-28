//! Accessibility snapshot fingerprinting and pane-anchored workbench overlay dirty tracking
//! (OSC 133 Command Blocks, IntelliSense prompt cursor, minimap scrollbar, and acrylic menu blur).

use super::context_menu::should_sync_context_menu_backdrop_blur;
use super::{MINIMAP_CONTENT_SYNC_MIN_INTERVAL, TerminalPaneView};
use gpui_kit::Context;
use pawsh_core::{
    CommandBlockVisualSpan, HyperlinkSpec, PaneId, TerminalModeFlags, TerminalSnapshot,
};
use pawsh_plugin_api::HookFlags;
use pawsh_term::worker::SessionWorkerHandle;
use pawsh_term::{LinkTarget, PromptSnapshot};
use pawsh_ui::a11y::TerminalA11yModeState;
use rustc_hash::FxHasher;
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Lightweight accessibility notification emitted by [`TerminalPaneView`] toward its owning
/// workbench without ever triggering a root workbench re-render (`cx.notify()`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaneA11yEvent {
    /// Active pane snapshot, cursor, selection, bounds, or hovered hyperlink updated.
    SnapshotOrStateChanged,
    /// Interactive Vi / Copy Mode or Quick Select Hints mode transitioned.
    ModeTransition,
    /// Multi-line paste safety confirmation modal opened with `(line_count, char_count)`.
    PasteConfirmOpened {
        line_count: usize,
        char_count: usize,
    },
    /// Multi-line paste safety confirmation modal closed (confirmed or cancelled).
    PasteConfirmClosed,
}

/// Optional callback forwarding pane accessibility events to [`pawsh_ui::a11y::A11yController`].
pub type A11yEventCallback = Rc<dyn Fn(PaneId, PaneA11yEvent, &mut gpui_kit::App)>;

/// Fast O(N) fingerprint over visible OSC 133 block spans (`0` when empty) used to detect
/// block scroll, appearance, disappearance, or collapse transitions with zero allocations.
#[inline]
pub fn visible_blocks_fingerprint(blocks: &[CommandBlockVisualSpan]) -> u64 {
    if blocks.is_empty() {
        return 0;
    }
    let mut hasher = FxHasher::default();
    blocks.len().hash(&mut hasher);
    for b in blocks {
        b.id.0.hash(&mut hasher);
        b.start_row.hash(&mut hasher);
        b.end_row.hash(&mut hasher);
        b.state.hash(&mut hasher);
        b.duration_ms.hash(&mut hasher);
        b.started_at_unix_ms.hash(&mut hasher);
        b.collapsed.hash(&mut hasher);
        b.hidden_lines.hash(&mut hasher);
        b.clipped_top.hash(&mut hasher);
        b.header_in_overscan_top.hash(&mut hasher);
        b.clipped_bottom.hash(&mut hasher);
    }
    // Never collide with the empty-slice sentinel `0`.
    hasher.finish().max(1)
}

pub(super) type CursorSignature = Option<(usize, usize, u64, u64)>;
pub(super) type MinimapSignature = (usize, usize, u64);

#[inline]
pub(super) fn snapshot_minimap_signature(snap: &TerminalSnapshot) -> MinimapSignature {
    (snap.display_offset, snap.history_size, snap.generation)
}

#[inline]
pub(super) fn compute_cursor_signature(
    snap: &TerminalSnapshot,
    prompt: Option<&PromptSnapshot>,
    os_cwd: Option<&str>,
    pane_in_mode: bool,
) -> CursorSignature {
    if pane_in_mode {
        return None;
    }
    let p = prompt?;
    let in_alt = snap.mode.contains(TerminalModeFlags::ALT_SCREEN);
    let show_cursor = snap.mode.contains(TerminalModeFlags::SHOW_CURSOR);
    let mouse_reporting = snap.mode.intersects(
        TerminalModeFlags::MOUSE_REPORT_CLICK
            | TerminalModeFlags::MOUSE_DRAG
            | TerminalModeFlags::MOUSE_MOTION,
    );
    if in_alt || !show_cursor || mouse_reporting || !snap.cursor.visible || snap.display_offset > 0
    {
        return None;
    }
    let mut input_hasher = FxHasher::default();
    p.input.hash(&mut input_hasher);
    0xff_u8.hash(&mut input_hasher);
    p.line_after_cursor.hash(&mut input_hasher);
    let mut cwd_hasher = FxHasher::default();
    snap.cwd.as_deref().hash(&mut cwd_hasher);
    0xff_u8.hash(&mut cwd_hasher);
    os_cwd.hash(&mut cwd_hasher);
    0xff_u8.hash(&mut cwd_hasher);
    p.cwd_hint.as_deref().hash(&mut cwd_hasher);
    Some((
        snap.cursor.row,
        snap.cursor.col,
        input_hasher.finish(),
        cwd_hasher.finish(),
    ))
}

impl TerminalPaneView {
    /// Registers an accessibility event callback paired with an O(1) atomic active-client hint
    /// so inactive sessions incur zero hashing, allocation, or callback overhead on output bursts.
    pub fn set_on_a11y_event(
        &mut self,
        active_hint: Arc<AtomicBool>,
        cb: Option<A11yEventCallback>,
    ) {
        self.a11y_active_hint = active_hint;
        self.on_a11y_event = cb;
        self.last_a11y_sync_fp = 0;
    }

    /// Builds [`TerminalA11yModeState`] reflecting this pane's live Vi Mode, Quick Select Hints,
    /// and hovered clickable hyperlink state for [`pawsh_ui::a11y::A11yController::sync_terminal`].
    #[must_use]
    pub fn a11y_mode_state(&self, session_label: Option<String>) -> TerminalA11yModeState {
        let active_hyperlink =
            self.hovered_link
                .as_ref()
                .map(|hovered| match &hovered.link.target {
                    LinkTarget::Osc8 { id, uri } => HyperlinkSpec {
                        id: id.clone(),
                        uri: Arc::clone(uri),
                    },
                    LinkTarget::Url(url) => HyperlinkSpec::new(url.as_str()),
                    LinkTarget::FilePath { .. } => {
                        HyperlinkSpec::new(hovered.display_target.as_str())
                    }
                });
        TerminalA11yModeState {
            vi_mode: self.is_vi_mode(),
            hints_mode: self.is_hints_mode(),
            hints_count: self.hint_session.as_ref().map_or(0, |s| s.hints().len()),
            active_hyperlink,
            session_label,
        }
    }

    #[inline]
    pub(super) fn emit_a11y_event(&self, event: PaneA11yEvent, cx: &mut Context<Self>) {
        if let Some(cb) = &self.on_a11y_event {
            cb(self.pane_id, event, cx);
        }
    }

    fn a11y_sync_fingerprint(&self) -> u64 {
        let mut hasher = FxHasher::default();
        self.snapshot.generation.hash(&mut hasher);
        self.snapshot.cursor.row.hash(&mut hasher);
        self.snapshot.cursor.col.hash(&mut hasher);
        self.snapshot.cursor.visible.hash(&mut hasher);
        self.snapshot.display_offset.hash(&mut hasher);
        if let Some(sel) = &self.snapshot.selection {
            let (start, end) = sel.ordered();
            true.hash(&mut hasher);
            start.line.hash(&mut hasher);
            start.col.hash(&mut hasher);
            end.line.hash(&mut hasher);
            end.col.hash(&mut hasher);
            sel.block.hash(&mut hasher);
        } else {
            false.hash(&mut hasher);
        }
        self.is_vi_mode().hash(&mut hasher);
        if let Some(vi) = &self.vi_state {
            vi.cursor.line.hash(&mut hasher);
            vi.cursor.col.hash(&mut hasher);
        }
        self.is_hints_mode().hash(&mut hasher);
        self.hint_session
            .as_ref()
            .map_or(0, |s| s.hints().len())
            .hash(&mut hasher);
        self.hovered_link
            .as_ref()
            .map(|h| h.display_target.as_str())
            .hash(&mut hasher);
        let b = self.bounds_cell.get();
        f32::from(b.origin.x).to_bits().hash(&mut hasher);
        f32::from(b.origin.y).to_bits().hash(&mut hasher);
        f32::from(b.size.width).to_bits().hash(&mut hasher);
        f32::from(b.size.height).to_bits().hash(&mut hasher);
        self.is_focused.hash(&mut hasher);
        hasher.finish().max(1)
    }

    #[inline]
    pub(super) fn emit_a11y_snapshot_if_active(&mut self, cx: &mut Context<Self>) {
        if !self.is_focused || !self.is_visible || !self.a11y_active_hint.load(Ordering::Relaxed) {
            return;
        }
        let fp = self.a11y_sync_fingerprint();
        if fp != self.last_a11y_sync_fp {
            self.last_a11y_sync_fp = fp;
            self.emit_a11y_event(PaneA11yEvent::SnapshotOrStateChanged, cx);
        }
    }

    /// Evaluates whether pane-anchored overlays (OSC 133 command blocks, focused IntelliSense
    /// prompt cursor, minimap scrollbar, or open context-menu acrylic blur) changed meaningfully
    /// for this visible pane, avoiding redundant root workbench repaints.
    pub(super) fn evaluate_overlay_sync_dirty(&mut self) -> bool {
        self.evaluate_overlay_sync_dirty_with_minimap_delay().0
    }

    fn evaluate_overlay_sync_dirty_with_minimap_delay(&mut self) -> (bool, Option<Duration>) {
        if self.on_overlay_sync.is_none() || !self.is_visible {
            return (false, None);
        }

        let blocks_changed = if self.command_blocks_overlay_active {
            let blocks_fp = visible_blocks_fingerprint(&self.snapshot.visible_blocks);
            let changed = blocks_fp != self.last_blocks_fp;
            self.last_blocks_fp = blocks_fp;
            changed
        } else {
            false
        };

        let intellisense_active = self.is_focused
            && self
                .worker
                .as_ref()
                .is_some_and(|w| (w.active_hooks_bits() & HookFlags::ON_INTELLISENSE.bits()) != 0);
        let cursor_sig = if intellisense_active {
            let prompt = self
                .worker
                .as_ref()
                .and_then(SessionWorkerHandle::latest_prompt_snapshot);
            let os_cwd = self.cached_working_directory();
            compute_cursor_signature(
                &self.snapshot,
                prompt.as_ref(),
                os_cwd.as_deref(),
                self.pane_in_mode(),
            )
        } else {
            None
        };
        let cursor_changed = intellisense_active && cursor_sig != self.last_cursor_sig;
        self.last_cursor_sig = cursor_sig;

        let minimap_sig = self
            .custom_scrollbar_active
            .then(|| snapshot_minimap_signature(&self.snapshot));
        let mut minimap_throttled_delay: Option<Duration> = None;
        let minimap_changed = if let Some(sig) = minimap_sig {
            if sig == self.last_minimap_sig {
                false
            } else if sig.0 != self.last_minimap_sig.0 || sig.1 < self.last_minimap_sig.1 {
                // Scroll position changed or history shrank (clear/reset/alt-screen): sync immediately.
                self.last_minimap_sig = sig;
                self.last_minimap_content_sync = Some(Instant::now());
                true
            } else {
                // Content-only / history-growth churn during PTY output floods: coalesce to ~8 Hz
                // with a trailing-edge flush scheduled when throttled so final burst output never stalls.
                let now = Instant::now();
                match self.last_minimap_content_sync {
                    None => {
                        self.last_minimap_sig = sig;
                        self.last_minimap_content_sync = Some(now);
                        true
                    }
                    Some(prev) => {
                        let elapsed = now.saturating_duration_since(prev);
                        if elapsed >= MINIMAP_CONTENT_SYNC_MIN_INTERVAL {
                            self.last_minimap_sig = sig;
                            self.last_minimap_content_sync = Some(now);
                            true
                        } else {
                            minimap_throttled_delay =
                                Some(MINIMAP_CONTENT_SYNC_MIN_INTERVAL.saturating_sub(elapsed));
                            false
                        }
                    }
                }
            }
        } else {
            false
        };

        let context_menu_blur_active = should_sync_context_menu_backdrop_blur(
            self.pane_context_menu.is_visible(),
            self.theme.components.acrylic_blur,
        ) && self.snapshot.generation != self.last_blur_sync_gen;
        if context_menu_blur_active {
            self.last_blur_sync_gen = self.snapshot.generation;
        }

        let any_changed =
            blocks_changed || cursor_changed || minimap_changed || context_menu_blur_active;
        if any_changed
            && !minimap_changed
            && let Some(sig) = minimap_sig
            && sig != self.last_minimap_sig
        {
            // Workbench is about to repaint for another overlay; advance minimap signature now.
            self.last_minimap_sig = sig;
            self.last_minimap_content_sync = Some(Instant::now());
            minimap_throttled_delay = None;
        }

        (any_changed, minimap_throttled_delay)
    }

    /// Checks whether the latest `self.snapshot` changed pane-anchored overlays, notifying the
    /// workbench ONLY on real overlay deltas.
    pub(super) fn sync_workbench_overlays_if_changed(&mut self, cx: &mut Context<Self>) {
        let (dirty, throttled_delay) = self.evaluate_overlay_sync_dirty_with_minimap_delay();
        if dirty {
            self.minimap_sync_task = None;
            if let Some(cb) = &self.on_overlay_sync {
                cb(cx);
            }
        } else if let Some(delay) = throttled_delay
            && self.minimap_sync_task.is_none()
        {
            self.minimap_sync_task = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(delay).await;
                let _ = this.update(cx, |pane, cx| {
                    pane.minimap_sync_task = None;
                    if !pane.custom_scrollbar_active || !pane.is_visible {
                        return;
                    }
                    let sig = snapshot_minimap_signature(&pane.snapshot);
                    if sig != pane.last_minimap_sig {
                        pane.last_minimap_sig = sig;
                        pane.last_minimap_content_sync = Some(Instant::now());
                        if let Some(cb) = &pane.on_overlay_sync {
                            cb(cx);
                        }
                    }
                });
            }));
        }
    }
}
