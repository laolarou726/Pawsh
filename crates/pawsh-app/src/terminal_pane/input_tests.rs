//! Table-driven unit tests for macOS `OptionAsAlt`, Left/Right Option detection,
//! non-US keyboard layouts (US, German QWERTZ, French AZERTY, Swedish/Nordic, Japanese JIS),
//! Windows AltGr (`prefer_character_input`), and Kitty Keyboard Protocol compliance.

use super::*;

fn gpui_keystroke(
    key: &str,
    key_char: Option<&str>,
    ctrl: bool,
    alt: bool,
    shift: bool,
    platform: bool,
) -> Keystroke {
    Keystroke {
        modifiers: gpui_kit::Modifiers {
            control: ctrl,
            alt,
            shift,
            platform,
            function: false,
        },
        key: key.to_string(),
        key_char: key_char.map(str::to_string),
    }
}

#[test]
fn option_key_side_decodes_macos_device_dependent_modifier_flags() {
    let opt = OptionKeySide::MACOS_OPTION_MASK;
    let left = OptionKeySide::MACOS_LEFT_OPTION_MASK;
    let right = OptionKeySide::MACOS_RIGHT_OPTION_MASK;

    assert_eq!(
        OptionKeySide::from_macos_modifier_flags(0),
        OptionKeySide::Unknown
    );
    assert_eq!(
        OptionKeySide::from_macos_modifier_flags(left),
        OptionKeySide::Unknown
    );
    assert_eq!(
        OptionKeySide::from_macos_modifier_flags(opt),
        OptionKeySide::Unknown
    );
    assert_eq!(
        OptionKeySide::from_macos_modifier_flags(opt | left),
        OptionKeySide::Left
    );
    assert_eq!(
        OptionKeySide::from_macos_modifier_flags(opt | right),
        OptionKeySide::Right
    );
    assert_eq!(
        OptionKeySide::from_macos_modifier_flags(opt | left | right),
        OptionKeySide::Both
    );
    // Safe in headless tests (no AppKit initialization or main-thread requirement crash).
    let _ = detect_current_macos_option_side();
}

#[test]
fn key_input_policy_evaluates_all_option_as_alt_modes_and_sides() {
    let cases = [
        (OptionAsAlt::None, OptionKeySide::Left, false),
        (OptionAsAlt::None, OptionKeySide::Right, false),
        (OptionAsAlt::None, OptionKeySide::Both, false),
        (OptionAsAlt::None, OptionKeySide::Unknown, false),
        (OptionAsAlt::Left, OptionKeySide::Left, true),
        (OptionAsAlt::Left, OptionKeySide::Right, false),
        (OptionAsAlt::Left, OptionKeySide::Both, true),
        (OptionAsAlt::Left, OptionKeySide::Unknown, false),
        (OptionAsAlt::Right, OptionKeySide::Left, false),
        (OptionAsAlt::Right, OptionKeySide::Right, true),
        (OptionAsAlt::Right, OptionKeySide::Both, true),
        (OptionAsAlt::Right, OptionKeySide::Unknown, false),
        (OptionAsAlt::Both, OptionKeySide::Left, true),
        (OptionAsAlt::Both, OptionKeySide::Right, true),
        (OptionAsAlt::Both, OptionKeySide::Both, true),
        (OptionAsAlt::Both, OptionKeySide::Unknown, true),
    ];
    for (mode, side, expected) in cases {
        assert_eq!(
            KeyInputPolicy::macos(mode, side).treats_alt_as_meta(),
            expected,
            "mode={mode:?} side={side:?}"
        );
    }
    assert!(KeyInputPolicy::non_macos().treats_alt_as_meta());
}

#[test]
fn macos_option_as_alt_matrix_covers_us_german_french_swedish_and_japanese_layouts() {
    use pawsh_core::TerminalSize;
    use pawsh_term::TerminalEngine;

    // (layout, desc, key, key_char, shift, composed_bytes, meta_legacy, meta_kitty_disambig)
    type OptionCase = (
        &'static str,
        &'static str,
        &'static str,
        &'static str,
        bool,
        &'static [u8],
        &'static [u8],
        &'static [u8],
    );
    let cases: &[OptionCase] = &[
        // US QWERTY
        (
            "US",
            "Option+b",
            "b",
            "∫",
            false,
            "∫".as_bytes(),
            b"\x1bb",
            b"\x1b[98;3u",
        ),
        (
            "US",
            "Option+Shift+b",
            "b",
            "ı",
            true,
            "ı".as_bytes(),
            b"\x1bB",
            b"\x1b[98:66;4u",
        ),
        (
            "US",
            "Option+Shift+.",
            ">",
            "˘",
            false,
            "˘".as_bytes(),
            b"\x1b>",
            b"\x1b[62;3u",
        ),
        // German (QWERTZ)
        (
            "DE-QWERTZ",
            "Option+L -> @",
            "l",
            "@",
            false,
            b"@",
            b"\x1bl",
            b"\x1b[108;3u",
        ),
        (
            "DE-QWERTZ",
            "Option+E -> €",
            "e",
            "€",
            false,
            "€".as_bytes(),
            b"\x1be",
            b"\x1b[101;3u",
        ),
        (
            "DE-QWERTZ",
            "Option+5 -> [",
            "5",
            "[",
            false,
            b"[",
            b"\x1b5",
            b"\x1b[53;3u",
        ),
        (
            "DE-QWERTZ",
            "Option+6 -> ]",
            "6",
            "]",
            false,
            b"]",
            b"\x1b6",
            b"\x1b[54;3u",
        ),
        (
            "DE-QWERTZ",
            "Option+7 -> |",
            "7",
            "|",
            false,
            b"|",
            b"\x1b7",
            b"\x1b[55;3u",
        ),
        (
            "DE-QWERTZ",
            "Option+8 -> {",
            "8",
            "{",
            false,
            b"{",
            b"\x1b8",
            b"\x1b[56;3u",
        ),
        (
            "DE-QWERTZ",
            "Option+9 -> }",
            "9",
            "}",
            false,
            b"}",
            b"\x1b9",
            b"\x1b[57;3u",
        ),
        (
            "DE-QWERTZ",
            "Option+Shift+7 -> \\",
            "/",
            "\\",
            false,
            b"\\",
            b"\x1b/",
            b"\x1b[47;3u",
        ),
        (
            "DE-QWERTZ",
            "Option+N -> ~",
            "n",
            "~",
            false,
            b"~",
            b"\x1bn",
            b"\x1b[110;3u",
        ),
        // French (AZERTY)
        (
            "FR-AZERTY",
            "Option+( -> {",
            "(",
            "{",
            false,
            b"{",
            b"\x1b(",
            b"\x1b[40;3u",
        ),
        (
            "FR-AZERTY",
            "Option+) -> }",
            ")",
            "}",
            false,
            b"}",
            b"\x1b)",
            b"\x1b[41;3u",
        ),
        (
            "FR-AZERTY",
            "Option+Shift+( -> [",
            "5",
            "[",
            false,
            b"[",
            b"\x1b5",
            b"\x1b[53;3u",
        ),
        (
            "FR-AZERTY",
            "Option+Shift+L -> |",
            "l",
            "|",
            true,
            b"|",
            b"\x1bL",
            b"\x1b[108:76;4u",
        ),
        (
            "FR-AZERTY",
            "Option+$ -> €",
            "$",
            "€",
            false,
            "€".as_bytes(),
            b"\x1b$",
            b"\x1b[36;3u",
        ),
        (
            "FR-AZERTY",
            "Option+Shift+/ -> \\",
            "/",
            "\\",
            false,
            b"\\",
            b"\x1b/",
            b"\x1b[47;3u",
        ),
        // Swedish (Nordic)
        (
            "SV-NORDIC",
            "Option+2 -> @",
            "2",
            "@",
            false,
            b"@",
            b"\x1b2",
            b"\x1b[50;3u",
        ),
        (
            "SV-NORDIC",
            "Option+4 -> $",
            "4",
            "$",
            false,
            b"$",
            b"\x1b4",
            b"\x1b[52;3u",
        ),
        (
            "SV-NORDIC",
            "Option+7 -> |",
            "7",
            "|",
            false,
            b"|",
            b"\x1b7",
            b"\x1b[55;3u",
        ),
        (
            "SV-NORDIC",
            "Option+8 -> [",
            "8",
            "[",
            false,
            b"[",
            b"\x1b8",
            b"\x1b[56;3u",
        ),
        (
            "SV-NORDIC",
            "Option+Shift+8 -> {",
            "(",
            "{",
            false,
            b"{",
            b"\x1b(",
            b"\x1b[40;3u",
        ),
        (
            "SV-NORDIC",
            "Option+Shift+9 -> }",
            ")",
            "}",
            false,
            b"}",
            b"\x1b)",
            b"\x1b[41;3u",
        ),
        (
            "SV-NORDIC",
            "Option+Shift+7 -> \\",
            "/",
            "\\",
            false,
            b"\\",
            b"\x1b/",
            b"\x1b[47;3u",
        ),
        // Japanese (JIS)
        (
            "JA-JIS",
            "Option+¥ -> \\",
            "¥",
            "\\",
            false,
            b"\\",
            "\x1b¥".as_bytes(),
            b"\x1b[165;3u",
        ),
    ];

    let legacy_engine = TerminalEngine::new(TerminalSize::new(80, 24), 100);
    let mut kitty_engine = TerminalEngine::new(TerminalSize::new(80, 24), 100);
    kitty_engine.process_bytes(b"\x1b[>7u");

    let compose_policies = [
        KeyInputPolicy::macos(OptionAsAlt::None, OptionKeySide::Left),
        KeyInputPolicy::macos(OptionAsAlt::None, OptionKeySide::Right),
        KeyInputPolicy::macos(OptionAsAlt::Left, OptionKeySide::Right),
        KeyInputPolicy::macos(OptionAsAlt::Right, OptionKeySide::Left),
    ];
    let meta_policies = [
        KeyInputPolicy::macos(OptionAsAlt::Both, OptionKeySide::Left),
        KeyInputPolicy::macos(OptionAsAlt::Both, OptionKeySide::Right),
        KeyInputPolicy::macos(OptionAsAlt::Both, OptionKeySide::Unknown),
        KeyInputPolicy::macos(OptionAsAlt::Left, OptionKeySide::Left),
        KeyInputPolicy::macos(OptionAsAlt::Right, OptionKeySide::Right),
    ];

    for &(layout, desc, key, key_char, shift, composed, meta_legacy, meta_kitty) in cases {
        let ks = gpui_keystroke(key, Some(key_char), false, true, shift, false);
        let down = KeyDownEvent {
            keystroke: ks.clone(),
            is_held: false,
            prefer_character_input: false,
        };

        for &policy in &compose_policies {
            let ev_down = key_down_to_terminal_input_with_policy(&down, policy)
                .unwrap_or_else(|| panic!("{layout} {desc} compose KeyDown"));
            assert_eq!(
                legacy_engine.encode_input(&ev_down),
                composed,
                "legacy compose mismatch for {layout} {desc} under {policy:?}"
            );
            assert_eq!(
                kitty_engine.encode_input(&ev_down),
                composed,
                "kitty disambig compose mismatch for {layout} {desc} under {policy:?}"
            );
            let ev_ks = keystroke_to_terminal_input_with_policy(&ks, policy)
                .unwrap_or_else(|| panic!("{layout} {desc} compose Keystroke"));
            assert_eq!(
                legacy_engine.encode_input(&ev_ks),
                composed,
                "keystroke compose mismatch for {layout} {desc} under {policy:?}"
            );
        }

        for &policy in &meta_policies {
            let ev_down = key_down_to_terminal_input_with_policy(&down, policy)
                .unwrap_or_else(|| panic!("{layout} {desc} meta KeyDown"));
            assert_eq!(
                legacy_engine.encode_input(&ev_down),
                meta_legacy,
                "legacy meta mismatch for {layout} {desc} under {policy:?}"
            );
            assert_eq!(
                kitty_engine.encode_input(&ev_down),
                meta_kitty,
                "kitty disambig meta mismatch for {layout} {desc} under {policy:?}"
            );
        }
    }
}

#[test]
fn shifted_symbols_prefer_platform_key_char_without_us_qwerty_mismapping() {
    use pawsh_core::TerminalSize;
    use pawsh_term::TerminalEngine;

    // (layout, desc, key, key_char, shift, legacy_bytes, kitty_full_bytes)
    type ShiftedCase = (
        &'static str,
        &'static str,
        &'static str,
        &'static str,
        bool,
        &'static [u8],
        &'static [u8],
    );
    let cases: &[ShiftedCase] = &[
        // US QWERTY
        ("US", "Shift+2 -> @", "@", "@", true, b"@", b"\x1b[64;2;64u"),
        (
            "US",
            "Shift+a -> A",
            "a",
            "A",
            true,
            b"A",
            b"\x1b[97:65;2;65u",
        ),
        // German QWERTZ
        (
            "DE-QWERTZ",
            "Shift+2 -> \" (key=\")",
            "\"",
            "\"",
            true,
            b"\"",
            b"\x1b[34;2;34u",
        ),
        (
            "DE-QWERTZ",
            "Shift+2 -> \" (key=2)",
            "2",
            "\"",
            true,
            b"\"",
            b"\x1b[34;2;34u",
        ),
        (
            "DE-QWERTZ",
            "Shift+7 -> /",
            "7",
            "/",
            true,
            b"/",
            b"\x1b[47;2;47u",
        ),
        (
            "DE-QWERTZ",
            "Shift+ß -> ?",
            "?",
            "?",
            true,
            b"?",
            b"\x1b[63;2;63u",
        ),
        (
            "DE-QWERTZ",
            "Shift+ö -> Ö",
            "ö",
            "Ö",
            true,
            "Ö".as_bytes(),
            b"\x1b[214;2;214u",
        ),
        // French AZERTY
        (
            "FR-AZERTY",
            "Shift+& -> 1",
            "&",
            "1",
            true,
            b"1",
            b"\x1b[49;2;49u",
        ),
        (
            "FR-AZERTY",
            "Shift+é -> 2",
            "é",
            "2",
            true,
            b"2",
            b"\x1b[50;2;50u",
        ),
        (
            "FR-AZERTY",
            "Shift+, -> ?",
            ",",
            "?",
            true,
            b"?",
            b"\x1b[63;2;63u",
        ),
        (
            "FR-AZERTY",
            "Shift+: -> /",
            ":",
            "/",
            true,
            b"/",
            b"\x1b[47;2;47u",
        ),
        // Swedish (Nordic)
        (
            "SV-NORDIC",
            "Shift+2 -> \"",
            "\"",
            "\"",
            true,
            b"\"",
            b"\x1b[34;2;34u",
        ),
        (
            "SV-NORDIC",
            "Shift+6 -> &",
            "&",
            "&",
            true,
            b"&",
            b"\x1b[38;2;38u",
        ),
        (
            "SV-NORDIC",
            "Shift+å -> Å",
            "å",
            "Å",
            true,
            "Å".as_bytes(),
            b"\x1b[197;2;197u",
        ),
        // Japanese (JIS)
        (
            "JA-JIS",
            "Shift+2 -> \"",
            "2",
            "\"",
            true,
            b"\"",
            b"\x1b[34;2;34u",
        ),
        (
            "JA-JIS",
            "Shift+: -> *",
            "*",
            "*",
            true,
            b"*",
            b"\x1b[42;2;42u",
        ),
        (
            "JA-JIS",
            "Shift+; -> +",
            "+",
            "+",
            true,
            b"+",
            b"\x1b[43;2;43u",
        ),
        (
            "JA-JIS",
            "Shift+^ -> ~",
            "~",
            "~",
            true,
            b"~",
            b"\x1b[126;2;126u",
        ),
        (
            "JA-JIS",
            "Shift+@ -> `",
            "@",
            "`",
            true,
            b"`",
            b"\x1b[96;2;96u",
        ),
        (
            "JA-JIS",
            "Unshifted ¥",
            "¥",
            "¥",
            false,
            "¥".as_bytes(),
            b"\x1b[165;;165u",
        ),
    ];

    let legacy_engine = TerminalEngine::new(TerminalSize::new(80, 24), 100);
    let mut kitty_full = TerminalEngine::new(TerminalSize::new(80, 24), 100);
    kitty_full.process_bytes(b"\x1b[>31u");

    for &(layout, desc, key, key_char, shift, expected_bytes, expected_kitty) in cases {
        let down = KeyDownEvent {
            keystroke: gpui_keystroke(key, Some(key_char), false, false, shift, false),
            is_held: false,
            prefer_character_input: false,
        };
        let ev = key_down_to_terminal_input_with_policy(
            &down,
            KeyInputPolicy::macos(OptionAsAlt::None, OptionKeySide::Unknown),
        )
        .unwrap_or_else(|| panic!("{layout} {desc}"));

        assert_eq!(
            legacy_engine.encode_input(&ev),
            expected_bytes,
            "legacy output mismatch for {layout} {desc}"
        );
        assert_eq!(
            kitty_full.encode_input(&ev),
            expected_kitty,
            "kitty full protocol mismatch for {layout} {desc}"
        );
    }
}

#[test]
fn non_printable_ctrl_alt_combos_altgr_and_macos_special_option_keys_stay_exact() {
    use pawsh_core::TerminalSize;
    use pawsh_term::TerminalEngine;

    let legacy_engine = TerminalEngine::new(TerminalSize::new(80, 24), 100);
    let mut kitty_alt = TerminalEngine::new(TerminalSize::new(80, 24), 100);
    // DISAMBIGUATE | REPORT_EVENT_TYPES | REPORT_ALTERNATE_KEYS (7)
    kitty_alt.process_bytes(b"\x1b[>7u");

    // 1. Ctrl+Shift+- reported as key='_' with key_char=None -> legacy 0x1f (^_),
    //    Kitty attaches US-QWERTY base_layout_key '-' (45) as fallback only.
    let ctrl_underscore = key_down_to_terminal_input_with_policy(
        &KeyDownEvent {
            keystroke: gpui_keystroke("_", None, true, false, true, false),
            is_held: false,
            prefer_character_input: false,
        },
        KeyInputPolicy::non_macos(),
    )
    .expect("ctrl+_");
    assert_eq!(legacy_engine.encode_input(&ctrl_underscore), b"\x1f");
    assert_eq!(kitty_alt.encode_input(&ctrl_underscore), b"\x1b[95::45;6u");

    // 2. Windows AltGr (`prefer_character_input = true`, Ctrl+Alt+Q -> `@`) emits `@` without ESC.
    let win_altgr = key_down_to_terminal_input_with_policy(
        &KeyDownEvent {
            keystroke: gpui_keystroke("q", Some("@"), true, true, false, false),
            is_held: false,
            prefer_character_input: true,
        },
        KeyInputPolicy::non_macos(),
    )
    .expect("altgr @");
    assert_eq!(legacy_engine.encode_input(&win_altgr), b"@");
    assert_eq!(kitty_alt.encode_input(&win_altgr), b"@");

    // 3. macOS Option+Left / Option+Backspace keep ALT even when option_as_alt = none.
    let mac_compose = KeyInputPolicy::macos(OptionAsAlt::None, OptionKeySide::Left);
    let opt_left = key_down_to_terminal_input_with_policy(
        &KeyDownEvent {
            keystroke: gpui_keystroke("left", None, false, true, false, false),
            is_held: false,
            prefer_character_input: false,
        },
        mac_compose,
    )
    .expect("option+left");
    assert_eq!(legacy_engine.encode_input(&opt_left), b"\x1b[1;3D");

    let opt_bs = key_down_to_terminal_input_with_policy(
        &KeyDownEvent {
            keystroke: gpui_keystroke("backspace", None, false, true, false, false),
            is_held: false,
            prefer_character_input: false,
        },
        mac_compose,
    )
    .expect("option+backspace");
    assert_eq!(legacy_engine.encode_input(&opt_bs), b"\x1b\x7f");

    // 4. Unassigned Option+letter with key_char=None under option_as_alt=none is suppressed
    //    (never leaks ESC+key).
    assert_eq!(
        key_down_to_terminal_input_with_policy(
            &KeyDownEvent {
                keystroke: gpui_keystroke("q", None, false, true, false, false),
                is_held: false,
                prefer_character_input: false,
            },
            mac_compose,
        ),
        None
    );

    // 5. Kitty press/repeat/release symmetry for macOS Option+b when option_as_alt = left.
    let mac_left_alt = KeyInputPolicy::macos(OptionAsAlt::Left, OptionKeySide::Left);
    let opt_b_repeat = key_down_to_terminal_input_with_policy(
        &KeyDownEvent {
            keystroke: gpui_keystroke("b", Some("∫"), false, true, false, false),
            is_held: true,
            prefer_character_input: false,
        },
        mac_left_alt,
    )
    .expect("option+b repeat");
    assert_eq!(kitty_alt.encode_input(&opt_b_repeat), b"\x1b[98;3:2u");

    let opt_b_release = key_up_to_terminal_input_with_policy(
        &KeyUpEvent {
            keystroke: gpui_keystroke("b", Some("∫"), false, true, false, false),
        },
        mac_left_alt,
    )
    .expect("option+b release");
    assert_eq!(kitty_alt.encode_input(&opt_b_release), b"\x1b[98;3:3u");
}
