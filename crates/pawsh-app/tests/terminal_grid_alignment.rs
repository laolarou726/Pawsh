//! Integration tests guarding terminal cell-grid alignment against grid-compressing
//! typographic ligatures (`Menlo`/`Monaco` `fi`/`fl`), GPUI `force_width` glyph-counting drift,
//! wide CJK fallback mismatches, and non-monotonic RTL glyph runs.

#[cfg(test)]
mod tests {
    use pawsh_app::terminal_pane::canvas::compute_grid_locked_glyph_positions;
    use pawsh_app::terminal_pane::font_plan::{
        build_font_features, feature_tag_enabled, has_grid_compressing_ligature,
        with_feature_disabled,
    };
    use pawsh_app::terminal_pane::prep::SegmentStride;

    #[test]
    fn ligature_grid_compression_guard_distinguishes_legacy_and_spec_fonts() {
        let w = 8.43f32;

        // Menlo/Monaco 1-cell `fi`/`fl` compression on "fi fl ff" (6 glyphs occupying 6 cells instead of 8).
        assert!(has_grid_compressing_ligature(6, 8, 6.0 * w, w));

        // JetBrains Mono: 8 glyphs, full 8-cell advance width.
        assert!(!has_grid_compressing_ligature(8, 8, 8.0 * w, w));

        // Spec-compliant 2-cell monospace ligature: 6 glyphs, full 8-cell advance width.
        assert!(!has_grid_compressing_ligature(6, 8, 8.0 * w, w));

        // Non-ligating narrow proportional font: 8/8 glyphs, narrower width -> NOT a ligature collapse.
        assert!(!has_grid_compressing_ligature(8, 8, 6.5 * w, w));

        // Degenerate inputs return false safely.
        assert!(!has_grid_compressing_ligature(0, 0, 0.0, w));
        assert!(!has_grid_compressing_ligature(6, 8, 6.0 * w, 0.0));
        assert!(!has_grid_compressing_ligature(6, 8, -10.0, w));
        assert!(!has_grid_compressing_ligature(6, 8, f32::NAN, w));

        // Feature toggling disables only the targeted tag while preserving calt and custom tags.
        let features = build_font_features(true, &["ss01".to_string()]);
        assert!(feature_tag_enabled(&features, "calt"));
        assert!(feature_tag_enabled(&features, "liga"));
        assert!(feature_tag_enabled(&features, "ss01"));
        assert!(!feature_tag_enabled(&features, "clig"));

        let without_liga = with_feature_disabled(&features, "liga");
        assert!(!feature_tag_enabled(&without_liga, "liga"));
        assert!(feature_tag_enabled(&without_liga, "calt"));
        assert!(feature_tag_enabled(&without_liga, "ss01"));

        let without_clig = with_feature_disabled(&without_liga, "clig");
        assert!(!feature_tag_enabled(&without_clig, "clig"));
        assert!(!feature_tag_enabled(&without_clig, "liga"));
        assert!(feature_tag_enabled(&without_clig, "calt"));
        assert!(feature_tag_enabled(&without_clig, "ss01"));
    }

    #[test]
    fn grid_lock_fixes_ifconfig_single_cell_shift() {
        let w = 8.43f32;
        let text = "ifconfig | gre";
        // Simulate Menlo `fi` ligature at byte index 5 collapsing columns 5 & 6 into 1 cell width.
        let glyphs = vec![
            (0, 0.0 * w),   // i
            (1, 1.0 * w),   // f
            (2, 2.0 * w),   // c
            (3, 3.0 * w),   // o
            (4, 4.0 * w),   // n
            (5, 5.0 * w),   // fi (collapsed 2 -> 1)
            (7, 6.0 * w),   // g (shifted 1 cell left!)
            (8, 7.0 * w),   // ' '
            (9, 8.0 * w),   // |
            (10, 9.0 * w),  // ' '
            (11, 10.0 * w), // g
            (12, 11.0 * w), // r
            (13, 12.0 * w), // e
        ];

        let plan =
            compute_grid_locked_glyph_positions(text, SegmentStride::Narrow, w, 13.0 * w, &glyphs);
        assert!(plan.is_monotonic);
        assert!(plan.needs_grid_lock);

        let expected_cols = [0, 1, 2, 3, 4, 5, 7, 8, 9, 10, 11, 12, 13];
        assert_eq!(plan.x_offsets.len(), expected_cols.len());
        for (idx, &col) in expected_cols.iter().enumerate() {
            let expected_x = col as f32 * w;
            assert!(
                (plan.x_offsets[idx] - expected_x).abs() < 1e-4,
                "glyph {idx} expected x={expected_x}, got {}",
                plan.x_offsets[idx]
            );
        }
    }

    #[test]
    fn grid_lock_fixes_multi_ligature_cumulative_drift() {
        let w = 8.43f32;
        let text = "ipfilter disabled flags 0x0";
        // Both `fi` (byte 2) and `fl` (byte 18) collapse to 1 cell -> `0x0` drifts 2 full cells left.
        let mut glyphs = Vec::new();
        let mut x_col = 0.0f32;
        let bytes = text.as_bytes();
        let mut i = 0usize;
        while i < bytes.len() {
            glyphs.push((i, x_col * w));
            x_col += 1.0;
            if bytes[i] == b'f' && matches!(bytes.get(i + 1), Some(b'i' | b'l')) {
                i += 2;
            } else {
                i += 1;
            }
        }

        let plan =
            compute_grid_locked_glyph_positions(text, SegmentStride::Narrow, w, x_col * w, &glyphs);
        assert!(plan.is_monotonic);
        assert!(plan.needs_grid_lock);

        // `0x0` starts at byte index 24 and must land cleanly at column 24, 25, 26.
        let Some(pos_0) = glyphs.iter().position(|&(idx, _)| idx == 24) else {
            panic!("expected byte 24 glyph");
        };
        assert!((plan.x_offsets[pos_0] - 24.0 * w).abs() < 1e-4);
        assert!((plan.x_offsets[pos_0 + 1] - 25.0 * w).abs() < 1e-4);
        assert!((plan.x_offsets[pos_0 + 2] - 26.0 * w).abs() < 1e-4);
    }

    #[test]
    fn grid_lock_keeps_spec_compliant_ligatures_on_native_path() {
        let w = 8.43f32;

        // GSUB Type 4 single-glyph 2-cell `->` and 3-cell `===` ligatures.
        let text = "a -> b === c";
        let glyphs = vec![
            (0, 0.0 * w),
            (1, 1.0 * w),
            (2, 2.0 * w), // `->` spanning cols 2..4
            (4, 4.0 * w),
            (5, 5.0 * w),
            (6, 6.0 * w),
            (7, 7.0 * w), // `===` spanning cols 7..10
            (10, 10.0 * w),
            (11, 11.0 * w),
        ];
        let plan =
            compute_grid_locked_glyph_positions(text, SegmentStride::Narrow, w, 12.0 * w, &glyphs);
        assert!(plan.is_monotonic);
        assert!(!plan.needs_grid_lock);

        // Spacer-based `calt` ligatures (JetBrains Mono style, 1 glyph per cell).
        let calt_glyphs: Vec<(usize, f32)> = (0..text.len()).map(|i| (i, i as f32 * w)).collect();
        let calt_plan = compute_grid_locked_glyph_positions(
            text,
            SegmentStride::Narrow,
            w,
            12.0 * w,
            &calt_glyphs,
        );
        assert!(calt_plan.is_monotonic);
        assert!(!calt_plan.needs_grid_lock);
    }

    #[test]
    fn grid_lock_preserves_multi_glyph_same_index_cluster_offsets() {
        let w = 8.43f32;
        let text = "a->b";
        // Two glyphs emitted for cluster byte index 1 (`->`) with relative +4.2px offset,
        // followed by `b` at byte index 3.
        let glyphs = vec![
            (0, 0.0 * w),
            (1, 1.0 * w),
            (1, 1.0 * w + 4.2),
            (3, 2.0 * w), // drifted 1 cell left
        ];
        let plan =
            compute_grid_locked_glyph_positions(text, SegmentStride::Narrow, w, 3.0 * w, &glyphs);
        assert!(plan.is_monotonic);
        assert!(plan.needs_grid_lock);
        assert!((plan.x_offsets[0] - 0.0).abs() < 1e-4);
        assert!((plan.x_offsets[1] - 1.0 * w).abs() < 1e-4);
        assert!((plan.x_offsets[2] - (1.0 * w + 4.2)).abs() < 1e-4);
        assert!((plan.x_offsets[3] - 3.0 * w).abs() < 1e-4);
    }

    #[test]
    fn grid_lock_aligns_wide_cjk_and_narrow_fallback_glyphs() {
        let w = 8.43f32;

        // CJK Wide segment whose fallback font advances 14.0px instead of 2 * 8.43 = 16.86px.
        let cjk = "中文终端";
        let cjk_glyphs: Vec<(usize, f32)> = cjk
            .char_indices()
            .enumerate()
            .map(|(ord, (byte_idx, _))| (byte_idx, ord as f32 * 14.0))
            .collect();
        let cjk_plan = compute_grid_locked_glyph_positions(
            cjk,
            SegmentStride::Wide,
            w,
            4.0 * 14.0,
            &cjk_glyphs,
        );
        assert!(cjk_plan.is_monotonic);
        assert!(cjk_plan.needs_grid_lock);
        assert_eq!(cjk_plan.x_offsets.len(), 4);
        for (ord, &actual) in cjk_plan.x_offsets.iter().enumerate() {
            let expected = ord as f32 * (w * 2.0);
            assert!((actual - expected).abs() < 1e-4);
        }

        // Non-ASCII Narrow segment where `❯` (3 UTF-8 bytes) has 11.0px natural advance.
        let prompt = "❯ ifconfig";
        let prompt_glyphs = vec![
            (0, 0.0),            // ❯ (cell 0)
            (3, 11.0),           // ' ' (cell 1)
            (4, 11.0 + w),       // i (cell 2)
            (5, 11.0 + 2.0 * w), // f (cell 3)
        ];
        let prompt_plan = compute_grid_locked_glyph_positions(
            prompt,
            SegmentStride::Narrow,
            w,
            11.0 + 9.0 * w,
            &prompt_glyphs,
        );
        assert!(prompt_plan.is_monotonic);
        assert!(prompt_plan.needs_grid_lock);
        assert!((prompt_plan.x_offsets[0] - 0.0).abs() < 1e-4);
        assert!((prompt_plan.x_offsets[1] - 1.0 * w).abs() < 1e-4);
        assert!((prompt_plan.x_offsets[2] - 2.0 * w).abs() < 1e-4);
        assert!((prompt_plan.x_offsets[3] - 3.0 * w).abs() < 1e-4);
    }

    #[test]
    fn grid_lock_detects_end_of_segment_compression_and_skips_rtl() {
        let w = 8.43f32;

        // End-of-segment compression: "fi" shaped as 1 glyph with width `1 * w` instead of `2 * w`.
        let fi_plan = compute_grid_locked_glyph_positions(
            "fi",
            SegmentStride::Narrow,
            w,
            1.0 * w,
            &[(0, 0.0)],
        );
        assert!(fi_plan.is_monotonic);
        assert!(fi_plan.needs_grid_lock);

        // Non-monotonic RTL glyph indices must preserve native visual order untouched.
        let rtl_text = "שלום";
        let rtl_glyphs = vec![(6, 0.0 * w), (4, 1.0 * w), (2, 2.0 * w), (0, 3.0 * w)];
        let rtl_plan = compute_grid_locked_glyph_positions(
            rtl_text,
            SegmentStride::Narrow,
            w,
            4.0 * w,
            &rtl_glyphs,
        );
        assert!(!rtl_plan.is_monotonic);
        assert!(!rtl_plan.needs_grid_lock);
        assert_eq!(rtl_plan.x_offsets, vec![0.0 * w, 1.0 * w, 2.0 * w, 3.0 * w]);
    }
}
