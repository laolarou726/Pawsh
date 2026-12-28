//! High-density config clamping, viewport slider geometry, click-to-offset projection,
//! bitmask run extraction, tick-cache deduplication, and theme color tests for `pawsh-plugin-minimap`.

use std::sync::Arc;

use gpui_kit::{Bounds, point, px, size};
use pawsh_core::{
    MinimapRun, PackedColor, PromptMark, PromptMarkStatus, ScrollbarMode, SearchMatch,
    SearchMatchSnapshot, SearchQuery, SessionId, SurfaceStyle, ThemePalette,
};
use pawsh_plugin_minimap::{
    MinimapConfig, MinimapPromptTickCache, MinimapSearchTickCache, MinimapState,
    compute_viewport_slider, extract_mask_runs, resolve_minimap_prompt_tick_color,
    resolve_minimap_run_color, y_to_display_offset,
};
use pawsh_ui::ResolvedTheme;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minimap_config_clamps_non_finite_and_out_of_range_values() {
        let nan_cfg = MinimapConfig {
            mode: ScrollbarMode::Minimap,
            width_px: f32::NAN,
            opacity: f32::INFINITY,
            show_search_markers: true,
            show_prompt_markers: false,
            reserve_space: true,
        }
        .clamped();
        assert_eq!(nan_cfg.width_px, MinimapConfig::DEFAULT_WIDTH_PX);
        assert_eq!(nan_cfg.opacity, MinimapConfig::DEFAULT_OPACITY);

        let low = MinimapConfig {
            mode: ScrollbarMode::Standard,
            width_px: -10.0,
            opacity: -5.0,
            show_search_markers: false,
            show_prompt_markers: false,
            reserve_space: false,
        }
        .clamped();
        assert_eq!(low.width_px, MinimapConfig::MIN_WIDTH_PX);
        assert_eq!(low.opacity, MinimapConfig::MIN_OPACITY);

        let high = MinimapConfig {
            mode: ScrollbarMode::Minimap,
            width_px: 1_000.0,
            opacity: 10.0,
            show_search_markers: true,
            show_prompt_markers: true,
            reserve_space: true,
        }
        .clamped();
        assert_eq!(high.width_px, MinimapConfig::MAX_WIDTH_PX);
        assert_eq!(high.opacity, MinimapConfig::MAX_OPACITY);

        // Malformed TOML falls back safely to defaults.
        let bad = toml::Value::Integer(42);
        assert_eq!(
            MinimapConfig::from_toml(Some(&bad)),
            MinimapConfig::default()
        );
    }

    #[test]
    fn viewport_slider_and_y_to_display_offset_roundtrip_across_scroll_positions() {
        // Zero history -> full track height at top, display offset always 0.
        let (y0, h0) = compute_viewport_slider(10.0, 400.0, 0.0, 0, 0, 24, 24);
        assert!((y0 - 10.0).abs() < 1e-4);
        assert!((h0 - 400.0).abs() < 1e-4);

        let bounds = Bounds::new(point(px(0.0), px(0.0)), size(px(72.0), px(400.0)));
        assert_eq!(y_to_display_offset(px(200.0), bounds, 0, 24), 0);

        // With 1,000 history lines: offset=0 (live bottom) puts slider at track bottom;
        // offset=1,000 (oldest top) puts slider at track top.
        let (y_bottom, h_bottom) = compute_viewport_slider(4.0, 392.0, 0.0, 0, 1_000, 24, 1_024);
        let (y_top, h_top) = compute_viewport_slider(4.0, 392.0, 1_000.0, 1_000, 1_000, 24, 1_024);
        assert!((h_bottom - h_top).abs() < 1e-4);
        assert!(y_top < y_bottom);
        assert!((y_top - 4.0).abs() < 1e-3);
        assert!(((y_bottom + h_bottom) - 396.0).abs() < 1e-2);

        // Pointer near top -> near history_size; pointer near bottom -> 0.
        let off_top = y_to_display_offset(px(4.0), bounds, 1_000, 24);
        let off_mid = y_to_display_offset(px(200.0), bounds, 1_000, 24);
        let off_bot = y_to_display_offset(px(396.0), bounds, 1_000, 24);
        assert_eq!(off_top, 1_000);
        assert!(off_mid > 350 && off_mid < 650, "mid offset={off_mid}");
        assert_eq!(off_bot, 0);
    }

    #[test]
    fn extract_mask_runs_bridges_single_bit_gaps_and_respects_output_capacity() {
        let mut out = [(0u8, 0u8); 8];
        assert_eq!(extract_mask_runs(0, &mut out), 0);
        assert_eq!(extract_mask_runs(u64::MAX, &mut []), 0);

        // Full 64-bit occupancy yields a single [0, 64) run.
        assert_eq!(extract_mask_runs(u64::MAX, &mut out), 1);
        assert_eq!(out[0], (0, 64));

        // Single-bit gap (0b101) is bridged into one run [0, 3).
        assert_eq!(extract_mask_runs(0b101, &mut out), 1);
        assert_eq!(out[0], (0, 3));

        // Two-bit gap (bits 0..2 and bits 4..6) produces two distinct runs.
        let mask = 0b11_0011u64;
        assert_eq!(extract_mask_runs(mask, &mut out), 2);
        assert_eq!(out[0], (0, 2));
        assert_eq!(out[1], (4, 6));

        // Small output slice truncates cleanly without panicking.
        let mut small = [(0u8, 0u8); 1];
        assert_eq!(extract_mask_runs(mask, &mut small), 1);
        assert_eq!(small[0], (0, 2));
    }

    #[test]
    fn tick_caches_deduplicate_and_avoid_redundant_rebuilds() {
        let mut search_cache = MinimapSearchTickCache::new();
        let snap = Arc::new(SearchMatchSnapshot {
            query: SearchQuery {
                pattern: "err".to_string(),
                case_sensitive: false,
                whole_word: false,
                use_regex: false,
            },
            matches: Arc::from(vec![
                SearchMatch::single_line(10, 0, 3),
                SearchMatch::single_line(11, 0, 3), // clusters into same 2px Y bucket
                SearchMatch::single_line(900, 0, 3),
            ]),
            active_index: Some(0),
            capped: false,
            generation: 1,
            error: None,
        });

        let first = search_cache.ensure_offsets(&snap, 1_000, 0, 400.0).to_vec();
        assert_ne!(first.len(), 0);
        assert_eq!(search_cache.rebuilds(), 1);
        // Identical parameters hit cache without incrementing rebuild count.
        let second = search_cache.ensure_offsets(&snap, 1_000, 0, 400.0).to_vec();
        assert_eq!(first, second);
        assert_eq!(search_cache.rebuilds(), 1);
        search_cache.clear();

        let mut prompt_cache = MinimapPromptTickCache::new();
        let marks: Arc<[PromptMark]> = Arc::from(vec![
            PromptMark {
                abs_line: 10,
                status: PromptMarkStatus::Success,
            },
            PromptMark {
                abs_line: 11,
                status: PromptMarkStatus::Failed, // higher severity overrides Success in same 2px bin
            },
            PromptMark {
                abs_line: 950,
                status: PromptMarkStatus::Running,
            },
        ]);
        let ticks = prompt_cache
            .ensure_ticks(&marks, 1_000, 0, 400.0, 2.0)
            .to_vec();
        assert_ne!(ticks.len(), 0);
        assert_eq!(prompt_cache.rebuilds(), 1);
        let _ = prompt_cache.ensure_ticks(&marks, 1_000, 0, 400.0, 2.0);
        assert_eq!(prompt_cache.rebuilds(), 1);
        prompt_cache.clear();
    }

    #[test]
    fn minimap_state_toggle_and_color_resolution_across_standard_and_high_contrast_themes() {
        let mut state = MinimapState::default();
        assert_eq!(state.toggle_mode(), ScrollbarMode::Minimap);
        assert_eq!(state.toggle_mode(), ScrollbarMode::Standard);

        let s1 = SessionId::new();
        let s2 = SessionId::new();
        let _ = state.session_handles(s1);
        let _ = state.drag_flag_for(s2);
        assert!(state.try_session_handles(s1).is_some());
        state.forget_session(s1);
        assert!(state.try_session_handles(s1).is_none());
        state.clear_sessions();

        let mut hc_palette = ThemePalette::core_default();
        hc_palette.high_contrast = true;
        let surface = SurfaceStyle::default();
        let std_theme = ResolvedTheme::resolve(&ThemePalette::core_default(), &surface);
        let hc_theme = ResolvedTheme::resolve(&hc_palette, &surface);

        for status in [
            PromptMarkStatus::Failed,
            PromptMarkStatus::Running,
            PromptMarkStatus::Success,
            PromptMarkStatus::Neutral,
        ] {
            let c1 = resolve_minimap_prompt_tick_color(status, &std_theme, 0.8);
            let c2 = resolve_minimap_prompt_tick_color(status, &hc_theme, 0.8);
            assert!(c1.a >= 0.20 && c1.a <= 1.0);
            assert!(c2.a >= 0.20 && c2.a <= 1.0);
        }

        let run = MinimapRun::new(0, 10, PackedColor::DEFAULT_FG, 0);
        let rc = resolve_minimap_run_color(run, &std_theme, true, 0.85);
        assert!(rc.a >= 0.08 && rc.a <= 1.0);
    }

    #[test]
    fn search_and_prompt_tick_caches_skip_evicted_and_out_of_range_lines() {
        let mut search_cache = MinimapSearchTickCache::new();
        let snap = Arc::new(SearchMatchSnapshot {
            query: SearchQuery {
                pattern: "hit".to_string(),
                case_sensitive: false,
                whole_word: false,
                use_regex: false,
            },
            matches: Arc::from(vec![
                // Completely evicted (< abs_top_line = 100) -> must be skipped (no phantom y=0 tick!).
                SearchMatch::single_line(5, 0, 3),
                SearchMatch::single_line(99, 0, 3),
                // Retained match at midpoint (abs_line = 350 out of [100, 600))
                SearchMatch::single_line(350, 0, 3),
                // Out-of-range match (>= abs_top_line + total_lines = 600) -> must be skipped.
                SearchMatch::single_line(900, 0, 3),
            ]),
            active_index: Some(0),
            capped: false,
            generation: 1,
            error: None,
        });

        let offsets = search_cache.ensure_offsets(&snap, 500, 100, 400.0);
        assert_eq!(
            offsets.len(),
            1,
            "evicted & out-of-range search matches must not emit phantom ticks: {offsets:?}"
        );
        assert!(
            (offsets[0] - 199.0).abs() < 2.0,
            "expected retained match near track midpoint, got {}",
            offsets[0]
        );

        let mut prompt_cache = MinimapPromptTickCache::new();
        let marks: Arc<[PromptMark]> = Arc::from(vec![
            PromptMark {
                abs_line: 40, // evicted (< 100)
                status: PromptMarkStatus::Failed,
            },
            PromptMark {
                abs_line: 350, // retained midpoint
                status: PromptMarkStatus::Success,
            },
            PromptMark {
                abs_line: 700, // out-of-range (>= 600)
                status: PromptMarkStatus::Failed,
            },
        ]);
        let ticks = prompt_cache.ensure_ticks(&marks, 500, 100, 400.0, 2.0);
        assert_eq!(ticks.len(), 1);
        assert_eq!(ticks[0].status, PromptMarkStatus::Success);
        assert!((ticks[0].rel_y - 199.0).abs() < 2.0);

        // Pointer mapping must always clamp cleanly within `0..=history_size`.
        let bounds = Bounds::new(point(px(0.0), px(0.0)), size(px(72.0), px(400.0)));
        assert!(y_to_display_offset(px(-100.0), bounds, 16_777_217, 24) <= 16_777_217);
        assert_eq!(y_to_display_offset(px(999.0), bounds, 16_777_217, 24), 0);
    }
}
