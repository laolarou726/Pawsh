mod simd_tests {
    use super::super::scanner::{
        GroundMatch, GroundScanResult, find_next_ground_trigger, find_next_ground_trigger_scalar,
    };

    #[test]
    fn ground_trigger_simd_matches_scalar_across_all_alignments_and_edge_cases() {
        let triggers: &[(&[u8], GroundMatch)] = &[
            (b"\x1b]", GroundMatch::Osc),
            (b"\x1b_", GroundMatch::Apc),
            (b"\x1bP", GroundMatch::Dcs),
            (b"\x1b[16t", GroundMatch::Csi16t),
        ];

        // Every trigger at every alignment offset 0..=80, with and without trailing padding.
        for &(needle, expected_kind) in triggers {
            for offset in 0..=80 {
                for tail_pad in [0usize, 1, 3, 5, 16, 32, 40] {
                    let mut buf = vec![b'a'; offset];
                    buf.extend_from_slice(needle);
                    buf.resize(buf.len() + tail_pad, b'z');
                    let got = find_next_ground_trigger(&buf);
                    let oracle = find_next_ground_trigger_scalar(&buf, 0);
                    assert_eq!(got, GroundScanResult::Match(offset, expected_kind));
                    assert_eq!(got, oracle);
                }
            }
        }

        // Trailing partial prefixes at every buffer length 0..=80.
        for &(suffix, expected_len) in &[
            (&b"\x1b"[..], 1usize),
            (&b"\x1b["[..], 2),
            (&b"\x1b[1"[..], 3),
            (&b"\x1b[16"[..], 4),
        ] {
            for prefix_len in 0..=80 {
                let mut buf = vec![b'x'; prefix_len];
                buf.extend_from_slice(suffix);
                assert_eq!(
                    find_next_ground_trigger(&buf),
                    GroundScanResult::TrailingPrefix(expected_len),
                    "prefix_len={prefix_len}, suffix={suffix:?}"
                );
                assert_eq!(
                    find_next_ground_trigger(&buf),
                    find_next_ground_trigger_scalar(&buf, 0)
                );
            }
        }

        // Heavy SGR + false-positive `\x1b[22t` + consecutive ESCs (`\x1b\x1b]`) inside same 32-byte lane.
        for prefix_len in 0..=40 {
            let mut buf = vec![b' '; prefix_len];
            buf.extend_from_slice(
                b"\x1b[38;2;255;128;0m\x1b[22t\x1b\x1b]133;A\x07tail_padding_bytes",
            );
            let got = find_next_ground_trigger(&buf);
            let oracle = find_next_ground_trigger_scalar(&buf, 0);
            assert_eq!(got, oracle, "mismatch at prefix_len={prefix_len}");
            assert_eq!(
                got,
                GroundScanResult::Match(prefix_len + 23, GroundMatch::Osc)
            );
        }

        // Pure heavy SGR stream (no intercepted triggers).
        let sgr_only =
            b"\x1b[1;38;2;10;20;30mhello\x1b[0m\x1b[22t\x1b[15t\x1b[17t\x1b[99;1H".repeat(8);
        assert_eq!(find_next_ground_trigger(&sgr_only), GroundScanResult::None);
        assert_eq!(
            find_next_ground_trigger_scalar(&sgr_only, 0),
            GroundScanResult::None
        );
    }
}
