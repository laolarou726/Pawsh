//! Edge-case & integration test density suite for `pawsh-term` OSC 133 semantic command
//! blocks, OSC 7/1337 CWD decoding, OSC 9/99/777 notifications & progress, prompt jump
//! navigation, output selection, chunk-boundary resilience, and width/command helpers.

use pawsh_core::{
    CommandBlockState, NotificationProtocol, TerminalNotificationUrgency, TerminalProgressState,
    TerminalSize,
};
use pawsh_term::{
    MAX_COMMAND_BLOCKS, PromptJumpOutcome, SelectOutputOutcome, TerminalEngine, char_display_width,
    is_ambiguous_wide_char, is_interactive_remote_command, is_interactive_subshell_command,
};

fn emit_block(engine: &mut TerminalEngine, cmd: &str, output: &str, exit_code: i32) {
    let seq = format!(
        "\x1b]133;A\x07user@host:~$ \x1b]133;B\x07{cmd}\r\n\
         \x1b]133;C\x07{output}\x1b]133;D;{exit_code}\x07"
    );
    engine.process_bytes(seq.as_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn osc133_lifecycle_extraction_secret_space_and_collapse_projection() {
        let mut engine = TerminalEngine::new(TerminalSize::new(80, 24), 512);
        emit_block(&mut engine, "ls -la", "file_a\r\nfile_b\r\n", 0);
        emit_block(&mut engine, " export TOKEN=secret", "set\r\n", 0);
        emit_block(&mut engine, "false", "boom\r\n", 1);

        let blocks = engine.command_blocks();
        assert_eq!(blocks.len(), 3);
        assert_eq!(
            blocks[0].state,
            CommandBlockState::Finished { exit_code: Some(0) }
        );
        assert_eq!(
            blocks[2].state,
            CommandBlockState::Finished { exit_code: Some(1) }
        );

        let id0 = blocks[0].id;
        let id1 = blocks[1].id;
        let id2 = blocks[2].id;
        assert_eq!(engine.extract_block_command(id0).as_deref(), Some("ls -la"));
        assert!(
            engine
                .extract_block_output(id0)
                .expect("block 0 output")
                .contains("file_a")
        );
        assert!(!engine.block_started_with_space(id0));
        assert!(engine.block_started_with_space(id1));

        // Toggle collapse and verify snapshot reflects collapsed block cleanly.
        assert!(engine.toggle_block_collapsed(id0));
        let collapsed = engine.sync_snapshot();
        assert!(
            collapsed
                .visible_blocks
                .iter()
                .any(|b| b.id == id0 && b.collapsed)
        );
        assert!(engine.set_block_collapsed(id0, false));
        assert!(!engine.set_block_collapsed(id0, false)); // idempotent no-op

        // Select last completed command output selects block 2's output span.
        let sel = engine.select_last_output();
        assert!(
            matches!(sel, SelectOutputOutcome::Selected { block_id, .. } if block_id == id2),
            "expected block 2 output selected, got {sel:?}"
        );
    }

    #[test]
    fn osc133_navigation_boundaries_empty_output_and_alt_screen_guard() {
        let mut engine = TerminalEngine::new(TerminalSize::new(80, 10), 256);
        assert_eq!(engine.jump_to_prev_prompt(), PromptJumpOutcome::NoMarks);
        assert_eq!(engine.jump_to_next_prompt(), PromptJumpOutcome::NoMarks);
        assert_eq!(
            engine.select_last_output(),
            SelectOutputOutcome::NoCompletedCommand
        );

        // Produce enough lines so earlier prompts scroll into scrollback history.
        for i in 0..8 {
            emit_block(
                &mut engine,
                &format!("cmd_{i}"),
                &format!("line_{i}_1\r\nline_{i}_2\r\nline_{i}_3\r\n"),
                0,
            );
        }

        assert!(matches!(
            engine.jump_to_prev_prompt(),
            PromptJumpOutcome::Jumped { .. }
        ));
        // Stepping up repeatedly reaches AtFirstPrompt without panicking.
        let mut hit_first = false;
        for _ in 0..32 {
            if engine.jump_to_prev_prompt() == PromptJumpOutcome::AtFirstPrompt {
                hit_first = true;
                break;
            }
        }
        assert!(
            hit_first,
            "expected jump_to_prev_prompt to reach AtFirstPrompt"
        );

        // Stepping down returns to live bottom and eventually AtLastPrompt.
        let mut hit_last = false;
        for _ in 0..32 {
            if engine.jump_to_next_prompt() == PromptJumpOutcome::AtLastPrompt {
                hit_last = true;
                break;
            }
        }
        assert!(
            hit_last,
            "expected jump_to_next_prompt to reach AtLastPrompt"
        );

        // A completed command with zero output lines reports EmptyOutput.
        emit_block(&mut engine, "true", "", 0);
        assert!(matches!(
            engine.select_last_output(),
            SelectOutputOutcome::EmptyOutput { .. }
        ));

        // Entering alternate screen disables prompt jumps and output selection cleanly.
        engine.process_bytes(b"\x1b[?1049h");
        assert_eq!(engine.jump_to_prev_prompt(), PromptJumpOutcome::NoMarks);
        assert_eq!(
            engine.select_last_output(),
            SelectOutputOutcome::NoCompletedCommand
        );
        engine.process_bytes(b"\x1b[?1049l");
    }

    #[test]
    fn osc7_osc1337_osc9_osc99_and_osc777_across_single_byte_chunks() {
        let mut engine = TerminalEngine::new(TerminalSize::new(80, 24), 128);
        let stream = concat!(
            "\x1b]7;file://devbox/home/alice/my%20project\x07",
            "\x1b]9;4;1;65\x07",
            "\x1b]9;Build succeeded\x07",
            "\x1b]99;i=job7:d=0:p=title:u=2;Deploy\x1b\\",
            "\x1b]99;i=job7:d=1:p=body;Cluster healthy\x1b\\",
            "\x1b]777;notify;AlertTitle;AlertBody\x07",
            "\x1b]1337;CurrentDir=/var/log/pawsh\x07",
            "plain_tail"
        );

        // Feed 1 byte at a time to stress every cross-chunk state machine transition.
        for b in stream.as_bytes() {
            engine.process_bytes(std::slice::from_ref(b));
        }

        assert_eq!(engine.cwd(), Some("/var/log/pawsh"));
        assert_eq!(engine.take_cwd_change().as_deref(), Some("/var/log/pawsh"));

        let prog = engine
            .take_progress_change()
            .expect("OSC 9;4 progress update expected");
        assert_eq!(prog.state, TerminalProgressState::Normal);
        assert_eq!(prog.progress, Some(65));

        let notifs = engine.take_notifications();
        assert_eq!(notifs.len(), 3);
        assert_eq!(notifs[0].protocol, NotificationProtocol::Osc9);
        assert_eq!(notifs[0].body, "Build succeeded");
        assert_eq!(notifs[1].protocol, NotificationProtocol::Osc99);
        assert_eq!(notifs[1].id.as_deref(), Some("job7"));
        assert_eq!(notifs[1].title.as_deref(), Some("Deploy"));
        assert_eq!(notifs[1].body, "Cluster healthy");
        assert_eq!(notifs[1].urgency, TerminalNotificationUrgency::Critical);
        assert_eq!(notifs[2].protocol, NotificationProtocol::Osc777);
        assert_eq!(notifs[2].title.as_deref(), Some("AlertTitle"));
        assert_eq!(notifs[2].body, "AlertBody");

        let snap = engine.sync_snapshot();
        let visible_text: String = snap
            .rows
            .iter()
            .flat_map(|r| r.cells.iter().map(|c| c.ch))
            .collect();
        assert!(visible_text.contains("plain_tail"));
    }

    #[test]
    fn oversized_osc_payload_is_discarded_without_corrupting_following_stream() {
        let mut engine = TerminalEngine::new(TerminalSize::new(80, 24), 64);
        let mut stream = Vec::with_capacity(12_000);
        stream.extend_from_slice(b"\x1b]9;");
        stream.resize(stream.len() + 10_000, b'A');
        stream.push(0x07);
        stream.extend_from_slice(b"AFTER_OVERFLOW_OK\r\n");

        engine.process_bytes(&stream);
        assert_eq!(engine.take_notifications().len(), 0);
        let snap = engine.sync_snapshot();
        let text: String = snap
            .rows
            .iter()
            .flat_map(|r| r.cells.iter().map(|c| c.ch))
            .collect();
        assert!(text.contains("AFTER_OVERFLOW_OK"));
    }

    #[test]
    fn command_block_retention_respects_max_cap() {
        let mut engine = TerminalEngine::new(TerminalSize::new(40, 10), 128);
        let mut bulk = String::new();
        for i in 0..(MAX_COMMAND_BLOCKS + 50) {
            bulk.push_str("\x1b]133;A\x07$ \x1b]133;B\x07x\r\n\x1b]133;C\x07\x1b]133;D;0\x07");
            if i % 256 == 255 {
                engine.process_bytes(bulk.as_bytes());
                bulk.clear();
            }
        }
        if !bulk.is_empty() {
            engine.process_bytes(bulk.as_bytes());
        }
        assert!(engine.command_blocks().len() <= MAX_COMMAND_BLOCKS);
    }

    #[test]
    fn width_and_interactive_command_classification_helpers() {
        assert_eq!(
            char_display_width('A', pawsh_core::AmbiguousWidth::Narrow),
            Some(1)
        );
        assert_eq!(
            char_display_width('中', pawsh_core::AmbiguousWidth::Narrow),
            Some(2)
        );
        assert!(is_ambiguous_wide_char('─'));
        assert_eq!(
            char_display_width('─', pawsh_core::AmbiguousWidth::Narrow),
            Some(1)
        );
        assert_eq!(
            char_display_width('─', pawsh_core::AmbiguousWidth::Wide),
            Some(2)
        );

        assert!(is_interactive_remote_command("ssh user@prod-host"));
        assert!(is_interactive_remote_command("sudo ssh bastion"));
        assert!(!is_interactive_remote_command("cargo test"));

        assert!(is_interactive_subshell_command("bash"));
        assert!(is_interactive_subshell_command("sudo -i"));
        assert!(!is_interactive_subshell_command("ls -la"));
    }
}
