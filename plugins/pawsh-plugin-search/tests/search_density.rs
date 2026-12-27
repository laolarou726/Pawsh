//! High-density state, cancellation, multi-session isolation, counter formatting,
//! and config round-trip tests for `pawsh-plugin-search`.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use pawsh_core::{
    MinimapSnapshot, SearchMatch, SearchMatchSnapshot, SearchQuery, SessionId, SessionScrollMetrics,
};
use pawsh_plugin_api::{HostAction, SearchOverlayStore, ServiceRegistry, TerminalSessionInspector};
use pawsh_plugin_search::{
    PaneSearchSession, SearchCoordinator, SearchPluginConfig, format_match_counter,
    nearest_match_index, step_match_index,
};

struct DensityMockInspector {
    matches: Vec<SearchMatch>,
    abs_top_line: u64,
    cleared: Arc<AtomicUsize>,
    searches_run: Arc<AtomicUsize>,
}

impl TerminalSessionInspector for DensityMockInspector {
    fn scroll_metrics(&self, _session_id: SessionId) -> Option<SessionScrollMetrics> {
        Some(SessionScrollMetrics {
            display_offset: 0,
            history_size: 500,
            screen_rows: 24,
            abs_top_line: self.abs_top_line,
            total_lines: 524,
            generation: 11,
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
        if cancel.load(Ordering::Acquire) != cancel_seq {
            return None;
        }
        self.searches_run.fetch_add(1, Ordering::AcqRel);
        Some(SearchMatchSnapshot {
            query: query.clone(),
            matches: Arc::from(self.matches.clone()),
            active_index: None,
            capped: false,
            generation: 11,
            error: None,
        })
    }

    fn clear_search_cache(&self, _session_id: SessionId) {
        self.cleared.fetch_add(1, Ordering::AcqRel);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn step_match_index_and_nearest_match_cover_all_edge_cases() {
        // Empty slice always resolves to 0 / None.
        assert_eq!(step_match_index(None, 0, true, true), 0);
        assert_eq!(step_match_index(Some(5), 0, false, false), 0);
        assert_eq!(nearest_match_index(&[], 42), None);

        // Starting from None selects first (forward) or last (backward).
        assert_eq!(step_match_index(None, 4, true, true), 0);
        assert_eq!(step_match_index(None, 4, false, true), 3);

        // Out-of-bounds active index clamps safely before stepping.
        assert_eq!(step_match_index(Some(99), 3, true, true), 0);
        assert_eq!(step_match_index(Some(99), 3, true, false), 2);
        assert_eq!(step_match_index(Some(99), 3, false, false), 1);

        // Nearest match before first, exact hit, between items, and past end.
        let matches = [
            SearchMatch::single_line(10, 0, 2),
            SearchMatch::single_line(25, 0, 2),
            SearchMatch::single_line(50, 0, 2),
        ];
        assert_eq!(nearest_match_index(&matches, 0), Some(0));
        assert_eq!(nearest_match_index(&matches, 25), Some(1));
        assert_eq!(nearest_match_index(&matches, 26), Some(2));
        assert_eq!(nearest_match_index(&matches, 999), Some(2));
    }

    #[test]
    fn format_match_counter_handles_zero_commas_and_cap_suffix() {
        assert_eq!(format_match_counter(None, 0, false), "0 / 0");
        assert_eq!(format_match_counter(Some(0), 999, false), "1 / 999");
        assert_eq!(format_match_counter(Some(4), 1_000, false), "5 / 1,000");
        assert_eq!(
            format_match_counter(Some(999_999), 100_000, true),
            "100000 / 100,000+"
        );
    }

    #[test]
    fn config_malformed_toml_falls_back_to_defaults_cleanly() {
        let bad = toml::Value::String("not-a-table".to_string());
        assert_eq!(
            SearchPluginConfig::from_toml(Some(&bad)),
            SearchPluginConfig::default()
        );

        let custom = SearchPluginConfig {
            case_sensitive_default: true,
            whole_word_default: true,
            use_regex_default: true,
            wrap_around: false,
            auto_jump_on_type: false,
        };
        let rt = SearchPluginConfig::from_toml(Some(&custom.to_toml()));
        assert_eq!(rt, custom);

        let sess = PaneSearchSession::new(custom);
        let q = sess.build_query();
        assert!(q.case_sensitive);
        assert!(q.whole_word);
        assert!(q.use_regex);
        assert!(q.is_empty());
    }

    #[test]
    fn coordinator_isolates_multiple_sessions_clears_on_empty_query_and_close_all() {
        let cleared = Arc::new(AtomicUsize::new(0));
        let searches_run = Arc::new(AtomicUsize::new(0));
        let inspector: Arc<dyn TerminalSessionInspector> = Arc::new(DensityMockInspector {
            matches: vec![
                SearchMatch::single_line(50, 0, 4),
                SearchMatch::single_line(110, 2, 6),
            ],
            abs_top_line: 100,
            cleared: Arc::clone(&cleared),
            searches_run: Arc::clone(&searches_run),
        });
        let store = Arc::new(SearchOverlayStore::new());
        let services = ServiceRegistry::new();
        services.register_core::<Arc<dyn TerminalSessionInspector>>(Arc::new(inspector));
        services.register_core::<SearchOverlayStore>(Arc::clone(&store));

        let coord = Arc::new(SearchCoordinator::default());
        coord.sync_services(&services);

        let s1 = SessionId::new();
        let s2 = SessionId::new();
        let _ = coord.open_for_session(s1);
        let _ = coord.open_for_session(s2);

        // Search only in s1 -> s2 remains unaffected.
        coord
            .inner
            .write()
            .sessions
            .get_mut(&s1)
            .expect("s1 open")
            .input
            .set_text("panic");
        coord.schedule_search(s1, true);
        assert!(store.get(s1).is_some());
        assert!(store.get(s2).is_none());
        assert_eq!(searches_run.load(Ordering::Acquire), 1);

        // Draining pending async actions produces refresh + scroll actions.
        let drained = coord.drain_pending_actions();
        assert!(drained.iter().any(|a| matches!(
            a,
            HostAction::ScrollSessionToAbsLine { session_id, abs_line: 110 } if *session_id == s1
        )));

        // Clearing s1's query immediately removes overlay without calling inspector again.
        coord
            .inner
            .write()
            .sessions
            .get_mut(&s1)
            .expect("s1 open")
            .input
            .clear();
        coord.schedule_search(s1, false);
        assert!(store.get(s1).is_none());
        assert_eq!(searches_run.load(Ordering::Acquire), 1);

        // Closing non-existent session emits no actions.
        assert!(coord.close_for_session(SessionId::new()).is_empty());

        // close_all clears both sessions and frees both engine caches.
        let close_all_actions = coord.close_all();
        assert!(close_all_actions.len() >= 2);
        assert_eq!(cleared.load(Ordering::Acquire), 3); // 1 from nonexistent + 2 from s1/s2
        assert!(coord.inner.read().sessions.is_empty());
    }
}
