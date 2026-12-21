//! Per-session search state, background task coordinator, and UI messages for `pawsh.search`.

use crate::config::SearchPluginConfig;
use parking_lot::{Mutex, RwLock};
use pawsh_core::{SearchMatch, SearchMatchSnapshot, SearchQuery, SessionId};
use pawsh_plugin_api::{
    AsyncRuntimeService, HostAction, SearchOverlayStore, ServiceRegistry, TerminalSessionInspector,
};
use pawsh_ui::TextEditState;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::sync::Notify;

/// Private UI messages dispatched through `HostAction::PluginMessage` to `SearchUiPlugin`.
#[derive(Clone, Copy, Debug)]
pub enum SearchMessage {
    FocusInput(SessionId),
    SetInputSelection {
        session_id: SessionId,
        anchor: Option<usize>,
        cursor: usize,
    },
    ClearQuery(SessionId),
    ToggleCase(SessionId),
    ToggleWholeWord(SessionId),
    ToggleRegex(SessionId),
    NextMatch(SessionId),
    PrevMatch(SessionId),
    Close(SessionId),
    SetConfig(SearchPluginConfig),
    ResetDefaults,
}

/// Active search bar state bound to a single terminal session.
#[derive(Clone, Debug)]
pub struct PaneSearchSession {
    pub open: bool,
    pub input_focused: bool,
    pub input: TextEditState,
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub use_regex: bool,
    pub cancel: Arc<AtomicU64>,
    pub latest_seq: u64,
    pub searching: bool,
    pub last_snapshot: Option<Arc<SearchMatchSnapshot>>,
    pub last_viewport_abs_top: u64,
}

impl PaneSearchSession {
    pub fn new(config: SearchPluginConfig) -> Self {
        Self {
            open: true,
            input_focused: true,
            input: TextEditState::default(),
            case_sensitive: config.case_sensitive_default,
            whole_word: config.whole_word_default,
            use_regex: config.use_regex_default,
            cancel: Arc::new(AtomicU64::new(0)),
            latest_seq: 0,
            searching: false,
            last_snapshot: None,
            last_viewport_abs_top: 0,
        }
    }

    pub fn build_query(&self) -> SearchQuery {
        SearchQuery {
            pattern: self.input.text().to_string(),
            case_sensitive: self.case_sensitive,
            whole_word: self.whole_word,
            use_regex: self.use_regex,
        }
    }

    /// Cancels any in-flight search for this session and returns the new sequence token.
    pub fn next_seq(&mut self) -> u64 {
        let next = self.cancel.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
        self.latest_seq = next;
        next
    }
}

/// Shared synchronized state for `SearchPlugin` and `SearchUiPlugin`.
#[derive(Default)]
pub struct SearchSharedState {
    pub active: bool,
    pub config: SearchPluginConfig,
    pub sessions: HashMap<SessionId, PaneSearchSession>,
    pub runtime: Option<tokio::runtime::Handle>,
    pub inspector: Option<Arc<dyn TerminalSessionInspector>>,
    pub overlay_store: Option<Arc<SearchOverlayStore>>,
}

/// Thread-safe subset of host actions that background search workers may enqueue.
#[derive(Clone, Copy, Debug)]
pub enum PendingSearchAction {
    RefreshSearchOverlay {
        session_id: SessionId,
    },
    NotifyPluginUi,
    ScrollSessionToAbsLine {
        session_id: SessionId,
        abs_line: u64,
    },
}

impl PendingSearchAction {
    fn into_host_action(self) -> HostAction {
        match self {
            Self::RefreshSearchOverlay { session_id } => {
                HostAction::RefreshSearchOverlay { session_id }
            }
            Self::NotifyPluginUi => HostAction::NotifyPluginUi,
            Self::ScrollSessionToAbsLine {
                session_id,
                abs_line,
            } => HostAction::ScrollSessionToAbsLine {
                session_id,
                abs_line,
            },
        }
    }
}

/// Thread-safe handle shared between `SearchPlugin`, `SearchUiPlugin`, and background search tasks.
pub struct SearchCoordinator {
    pub inner: RwLock<SearchSharedState>,
    pub pending_actions: Mutex<Vec<PendingSearchAction>>,
    pub result_notify: Arc<Notify>,
}

impl Default for SearchCoordinator {
    fn default() -> Self {
        Self {
            inner: RwLock::new(SearchSharedState::default()),
            pending_actions: Mutex::new(Vec::new()),
            result_notify: Arc::new(Notify::new()),
        }
    }
}

impl SearchCoordinator {
    pub fn sync_services(&self, services: &ServiceRegistry) {
        let mut st = self.inner.write();
        if st.runtime.is_none()
            && let Some(rt) = services.get::<AsyncRuntimeService>()
        {
            st.runtime = Some(rt.handle().clone());
        }
        if let Some(insp) = services.get::<Arc<dyn TerminalSessionInspector>>() {
            st.inspector = Some(Arc::clone(insp.as_ref()));
        }
        if let Some(store) = services.get::<SearchOverlayStore>() {
            st.overlay_store = Some(store);
        }
    }

    pub fn push_async_actions(&self, actions: Vec<PendingSearchAction>) {
        if actions.is_empty() {
            return;
        }
        self.pending_actions.lock().extend(actions);
        self.result_notify.notify_one();
    }

    pub fn drain_pending_actions(&self) -> Vec<HostAction> {
        std::mem::take(&mut *self.pending_actions.lock())
            .into_iter()
            .map(PendingSearchAction::into_host_action)
            .collect()
    }

    /// Opens (or re-focuses and selects existing query text in) the search bar for `session_id`.
    pub fn open_for_session(self: &Arc<Self>, session_id: SessionId) -> Vec<HostAction> {
        let (retrigger, inspector_opt) = {
            let mut st = self.inner.write();
            let config = st.config;
            let inspector = st.inspector.clone();
            let entry = st
                .sessions
                .entry(session_id)
                .or_insert_with(|| PaneSearchSession::new(config));
            entry.open = true;
            entry.input_focused = true;
            if !entry.input.is_empty() {
                entry.input.select_all();
            }
            (!entry.input.is_empty(), inspector)
        };
        if let Some(insp) = inspector_opt
            && let Some(metrics) = insp.scroll_metrics(session_id)
            && let Some(sess) = self.inner.write().sessions.get_mut(&session_id)
        {
            sess.last_viewport_abs_top = metrics.abs_top_line;
        }
        if retrigger {
            self.schedule_search(session_id, true);
        }
        vec![HostAction::NotifyPluginUi]
    }

    /// Closes the search bar for `session_id`, clears highlights, and frees engine search cache.
    pub fn close_for_session(&self, session_id: SessionId) -> Vec<HostAction> {
        let (inspector, overlay_store, was_open) = {
            let mut st = self.inner.write();
            let removed = st.sessions.remove(&session_id);
            if let Some(sess) = &removed {
                sess.cancel.fetch_add(1, Ordering::AcqRel);
            }
            (
                st.inspector.clone(),
                st.overlay_store.clone(),
                removed.is_some(),
            )
        };
        if let Some(store) = overlay_store {
            store.remove(session_id);
        }
        if let Some(insp) = inspector {
            insp.clear_search_cache(session_id);
        }
        if was_open {
            vec![
                HostAction::RefreshSearchOverlay { session_id },
                HostAction::NotifyPluginUi,
            ]
        } else {
            Vec::new()
        }
    }

    /// Closes all active session search bars and frees all cached search indices (on deactivate).
    pub fn close_all(&self) -> Vec<HostAction> {
        let (session_ids, inspector, overlay_store) = {
            let mut st = self.inner.write();
            let mut ids = Vec::with_capacity(st.sessions.len());
            for (sid, sess) in st.sessions.drain() {
                sess.cancel.fetch_add(1, Ordering::AcqRel);
                ids.push(sid);
            }
            (ids, st.inspector.clone(), st.overlay_store.clone())
        };
        let mut actions = Vec::with_capacity(session_ids.len() + 1);
        for sid in session_ids {
            if let Some(store) = &overlay_store {
                store.remove(sid);
            }
            if let Some(insp) = &inspector {
                insp.clear_search_cache(sid);
            }
            actions.push(HostAction::RefreshSearchOverlay { session_id: sid });
        }
        if !actions.is_empty() {
            actions.push(HostAction::NotifyPluginUi);
        }
        actions
    }

    /// Steps to the next (`forward == true`) or previous (`forward == false`) match for `session_id`.
    pub fn step_match(&self, session_id: SessionId, forward: bool) -> Vec<HostAction> {
        let (updated_snap, target_line, overlay_store) = {
            let mut st = self.inner.write();
            let wrap = st.config.wrap_around;
            let store = st.overlay_store.clone();
            let Some(sess) = st.sessions.get_mut(&session_id) else {
                return Vec::new();
            };
            let Some(prev) = sess.last_snapshot.as_ref() else {
                return Vec::new();
            };
            if prev.matches.is_empty() {
                return Vec::new();
            }
            let next_idx = step_match_index(prev.active_index, prev.matches.len(), forward, wrap);
            let target_abs = prev.matches[next_idx].abs_line;
            let mut cloned = (**prev).clone();
            cloned.active_index = Some(next_idx);
            let new_arc = Arc::new(cloned);
            sess.last_snapshot = Some(Arc::clone(&new_arc));
            (Some(new_arc), Some(target_abs), store)
        };

        if let (Some(store), Some(snap)) = (overlay_store, updated_snap) {
            store.set(session_id, snap);
        }
        let mut actions = vec![
            HostAction::RefreshSearchOverlay { session_id },
            HostAction::NotifyPluginUi,
        ];
        if let Some(abs_line) = target_line {
            actions.push(HostAction::ScrollSessionToAbsLine {
                session_id,
                abs_line,
            });
        }
        actions
    }

    /// Schedules an asynchronous SIMD search on `"pawsh-io"` for `session_id`.
    /// Cancels any previous in-flight search immediately via atomic sequence bump.
    pub fn schedule_search(self: &Arc<Self>, session_id: SessionId, jump_to_nearest: bool) {
        let (query, cancel, seq, runtime, inspector, overlay_store, auto_jump, viewport_top) = {
            let mut st = self.inner.write();
            let auto_jump = jump_to_nearest && st.config.auto_jump_on_type;
            let runtime = st.runtime.clone();
            let inspector = st.inspector.clone();
            let overlay_store = st.overlay_store.clone();
            let Some(sess) = st.sessions.get_mut(&session_id) else {
                return;
            };
            let seq = sess.next_seq();
            let query = sess.build_query();
            let cancel = Arc::clone(&sess.cancel);
            let viewport_top = sess.last_viewport_abs_top;

            if query.is_empty() {
                sess.searching = false;
                sess.last_snapshot = None;
                (
                    query,
                    cancel,
                    seq,
                    runtime,
                    inspector,
                    overlay_store,
                    false,
                    viewport_top,
                )
            } else {
                sess.searching = true;
                (
                    query,
                    cancel,
                    seq,
                    runtime,
                    inspector,
                    overlay_store,
                    auto_jump,
                    viewport_top,
                )
            }
        };

        // Empty query clears highlights immediately without spawning a task.
        if query.is_empty() {
            if let Some(store) = overlay_store {
                store.remove(session_id);
            }
            self.push_async_actions(vec![
                PendingSearchAction::RefreshSearchOverlay { session_id },
                PendingSearchAction::NotifyPluginUi,
            ]);
            return;
        }

        let Some(inspector) = inspector else {
            return;
        };

        let coord = Arc::clone(self);
        let run_job = move || {
            let viewport_anchor = inspector
                .scroll_metrics(session_id)
                .map_or(viewport_top, |m| m.abs_top_line);
            let Some(mut snap) =
                inspector.search_session(session_id, &query, Arc::clone(&cancel), seq)
            else {
                return;
            };

            // Pick the match nearest to the visible viewport top for smooth navigation.
            snap.active_index = nearest_match_index(&snap.matches, viewport_anchor);
            let jump_line = auto_jump
                .then(|| snap.active_match().map(|m| m.abs_line))
                .flatten();

            let snap_arc = Arc::new(snap);
            let committed = {
                let mut st = coord.inner.write();
                if let Some(sess) = st.sessions.get_mut(&session_id)
                    && sess.open
                    && sess.latest_seq == seq
                {
                    sess.searching = false;
                    sess.last_viewport_abs_top = viewport_anchor;
                    sess.last_snapshot = Some(Arc::clone(&snap_arc));
                    true
                } else {
                    false
                }
            };

            if !committed {
                return;
            }

            if let Some(store) = &overlay_store {
                store.set(session_id, snap_arc);
            }
            let mut actions = vec![
                PendingSearchAction::RefreshSearchOverlay { session_id },
                PendingSearchAction::NotifyPluginUi,
            ];
            if let Some(abs_line) = jump_line {
                actions.push(PendingSearchAction::ScrollSessionToAbsLine {
                    session_id,
                    abs_line,
                });
            }
            coord.push_async_actions(actions);
        };

        if let Some(rt) = runtime {
            rt.spawn_blocking(run_job);
        } else {
            // Deterministic synchronous fallback for unit tests without a Tokio runtime.
            run_job();
        }
    }
}

/// Computes the next or previous active match index in `0..len`.
#[inline]
pub fn step_match_index(current: Option<usize>, len: usize, forward: bool, wrap: bool) -> usize {
    if len == 0 {
        return 0;
    }
    match current {
        None => {
            if forward {
                0
            } else {
                len - 1
            }
        }
        Some(idx) => {
            let clamped = idx.min(len - 1);
            if forward {
                if clamped + 1 < len {
                    clamped + 1
                } else if wrap {
                    0
                } else {
                    len - 1
                }
            } else if clamped > 0 {
                clamped - 1
            } else if wrap {
                len - 1
            } else {
                0
            }
        }
    }
}

/// Finds the match nearest to `target_abs_line` in a sorted slice of [`SearchMatch`]es.
#[inline]
pub fn nearest_match_index(matches: &[SearchMatch], target_abs_line: u64) -> Option<usize> {
    if matches.is_empty() {
        return None;
    }
    let idx = matches.partition_point(|m| m.abs_line < target_abs_line);
    if idx < matches.len() {
        Some(idx)
    } else {
        Some(matches.len() - 1)
    }
}

/// Formats a compact human-readable match counter (e.g. `"3 / 128"`, `"1 / 100,000+"`).
pub fn format_match_counter(active_index: Option<usize>, total: usize, capped: bool) -> String {
    let cur = active_index.map_or(0, |i| i.saturating_add(1).min(total));
    let total_str = format_with_commas(total);
    if capped {
        format!("{cur} / {total_str}+")
    } else {
        format!("{cur} / {total_str}")
    }
}

fn format_with_commas(n: usize) -> String {
    let s = n.to_string();
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (idx, &b) in bytes.iter().enumerate() {
        if idx > 0 && (bytes.len() - idx).is_multiple_of(3) {
            out.push(',');
        }
        out.push(b as char);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::{MinimapSnapshot, SessionScrollMetrics};
    use std::sync::atomic::AtomicUsize;

    struct MockInspector {
        matches: Vec<SearchMatch>,
        cleared: Arc<AtomicUsize>,
    }

    impl TerminalSessionInspector for MockInspector {
        fn scroll_metrics(&self, _session_id: SessionId) -> Option<SessionScrollMetrics> {
            Some(SessionScrollMetrics {
                display_offset: 0,
                history_size: 100,
                screen_rows: 24,
                abs_top_line: 100,
                total_lines: 124,
                generation: 7,
            })
        }

        fn sample_minimap(
            &self,
            _session_id: SessionId,
            _max_buckets: usize,
        ) -> Option<Arc<MinimapSnapshot>> {
            None
        }

        fn search_session(
            &self,
            _session_id: SessionId,
            query: &SearchQuery,
            cancel: Arc<AtomicU64>,
            cancel_seq: u64,
        ) -> Option<SearchMatchSnapshot> {
            if cancel.load(Ordering::Relaxed) != cancel_seq {
                return None;
            }
            Some(SearchMatchSnapshot {
                query: query.clone(),
                matches: Arc::from(self.matches.clone()),
                active_index: None,
                capped: false,
                generation: 7,
                error: None,
            })
        }

        fn clear_search_cache(&self, _session_id: SessionId) {
            self.cleared.fetch_add(1, Ordering::AcqRel);
        }
    }

    #[test]
    fn match_stepping_counter_formatting_and_coordinator_lifecycle() {
        assert_eq!(step_match_index(Some(0), 3, true, true), 1);
        assert_eq!(step_match_index(Some(2), 3, true, true), 0);
        assert_eq!(step_match_index(Some(2), 3, true, false), 2);
        assert_eq!(step_match_index(Some(0), 3, false, true), 2);
        assert_eq!(step_match_index(Some(0), 3, false, false), 0);
        assert_eq!(format_match_counter(Some(0), 100_000, true), "1 / 100,000+");
        assert_eq!(format_match_counter(Some(2), 42, false), "3 / 42");

        let sid = SessionId::new();
        let cleared = Arc::new(AtomicUsize::new(0));
        let inspector: Arc<dyn TerminalSessionInspector> = Arc::new(MockInspector {
            matches: vec![
                SearchMatch {
                    abs_line: 20,
                    start_col: 0,
                    end_col: 3,
                },
                SearchMatch {
                    abs_line: 105,
                    start_col: 4,
                    end_col: 7,
                },
                SearchMatch {
                    abs_line: 120,
                    start_col: 2,
                    end_col: 5,
                },
            ],
            cleared: Arc::clone(&cleared),
        });
        let store = Arc::new(SearchOverlayStore::new());
        let services = ServiceRegistry::new();
        services.register_core::<Arc<dyn TerminalSessionInspector>>(Arc::new(inspector));
        services.register_core::<SearchOverlayStore>(Arc::clone(&store));

        let coord = Arc::new(SearchCoordinator::default());
        coord.sync_services(&services);
        let _ = coord.open_for_session(sid);
        coord
            .inner
            .write()
            .sessions
            .get_mut(&sid)
            .unwrap()
            .input
            .set_text("err");
        coord.schedule_search(sid, true);

        // Nearest match to abs_top_line=100 is index 1 (abs_line=105).
        let stored = store.get(sid).expect("store should have search snapshot");
        assert_eq!(stored.matches.len(), 3);
        assert_eq!(stored.active_index, Some(1));

        // Step next -> index 2 (abs_line=120).
        let actions = coord.step_match(sid, true);
        assert!(actions.iter().any(|a| matches!(
            a,
            HostAction::ScrollSessionToAbsLine { session_id, abs_line }
                if *session_id == sid && *abs_line == 120
        )));
        assert_eq!(store.get(sid).unwrap().active_index, Some(2));

        // Close clears overlay store and calls inspector.clear_search_cache.
        let close_actions = coord.close_for_session(sid);
        assert!(
            close_actions
                .iter()
                .any(|a| matches!(a, HostAction::RefreshSearchOverlay { session_id } if *session_id == sid))
        );
        assert!(store.get(sid).is_none());
        assert_eq!(cleared.load(Ordering::Acquire), 1);
    }
}
