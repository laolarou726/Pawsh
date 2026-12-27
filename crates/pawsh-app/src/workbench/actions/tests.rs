//! Unit tests for Core command registration, default keybinding conflict freedom,
//! cross-window tab UUID command serialization, and spatial split-pane operations.

use super::*;
use pawsh_config::{KeybindingPlatform, KeybindingsConfig};
use pawsh_core::{SpatialDirection, SplitDirection, TabId, WindowId};
use pawsh_plugin_api::{CommandId, CommandRegistry, CommandSpec};

#[test]
fn register_core_commands_gates_check_updates_on_platform() {
    let mut registry = CommandRegistry::new();
    register_core_commands(&mut registry);

    let has_check_updates = registry
        .all()
        .iter()
        .any(|c| c.id.as_str() == "core.check_updates");
    #[cfg(target_os = "linux")]
    assert!(!has_check_updates);
    #[cfg(not(target_os = "linux"))]
    assert!(has_check_updates);

    let about = registry
        .all()
        .iter()
        .find(|c| c.id.as_str() == "core.open_about")
        .expect("core.open_about command registered");
    #[cfg(target_os = "linux")]
    assert!(!about.description.to_ascii_lowercase().contains("update"));
    #[cfg(not(target_os = "linux"))]
    assert!(about.description.to_ascii_lowercase().contains("update"));

    for id in [
        "core.next_tab",
        "core.prev_tab",
        "core.select_tab_1_9",
        "core.scroll_page_up",
        "core.scroll_page_down",
        "core.scroll_to_bottom",
        "core.prev_prompt",
        "core.next_prompt",
        "core.select_last_output",
        "core.quit",
    ] {
        let spec = registry
            .get(&CommandId::from(id))
            .unwrap_or_else(|| panic!("expected core shortcut command {id}"));
        assert!(
            spec.shortcut_hint_macos.is_some() && spec.shortcut_hint_other.is_some(),
            "core command {id} should expose platform shortcut hints"
        );
        if id == "core.select_tab_1_9" {
            assert!(!spec.show_in_palette);
        }
    }

    for id in [
        "core.prev_prompt",
        "core.next_prompt",
        "core.select_last_output",
        "core.copy_last_output",
        "core.copy_last_command",
        "core.rerun_last_command",
    ] {
        let spec = registry
            .get(&CommandId::from(id))
            .unwrap_or_else(|| panic!("expected P2.1 prompt command {id}"));
        assert!(spec.show_in_palette, "{id} must appear in Command Palette");
        assert!(
            !spec.description.is_empty(),
            "{id} must have a non-empty description"
        );
    }

    for id in [
        "core.option_as_alt_cycle",
        "core.option_as_alt_none",
        "core.option_as_alt_left",
        "core.option_as_alt_right",
        "core.option_as_alt_both",
    ] {
        let registered = registry.get(&CommandId::from(id)).is_some();
        #[cfg(target_os = "macos")]
        assert!(registered, "expected macOS command {id} to be registered");
        #[cfg(not(target_os = "macos"))]
        assert!(
            !registered,
            "macOS-only command {id} should not clutter non-macOS palette"
        );
    }
}

#[test]
fn keybinding_overrides_support_rebind_multi_chord_and_explicit_unbind() {
    let mut reg = CommandRegistry::new();
    register_core_commands(&mut reg);
    reg.register(
        CommandSpec::new("broadcast.toggle", "pawsh.broadcast", "Broadcast").with_keybinding(
            pawsh_plugin_api::KeybindingSpec::new("cmd-shift-b", "ctrl-alt-b"),
        ),
    );

    let mut overrides = KeybindingsConfig::new();
    overrides.bind_many("core.new_tab", ["ctrl-t", "alt-t"]);
    overrides.unbind("core.quit");
    overrides.bind("broadcast.toggle", "ctrl-alt-m");

    let resolved =
        resolve_effective_bindings_for_platform(&reg, &overrides, None, KeybindingPlatform::Other);
    let new_tab_chords: Vec<&str> = resolved
        .iter()
        .filter(|(id, _, _)| id == "core.new_tab")
        .map(|(_, c, _)| c.as_str())
        .collect();
    assert_eq!(new_tab_chords, vec!["ctrl-t", "alt-t"]);

    assert!(
        !resolved.iter().any(|(id, _, _)| id == "core.quit"),
        "explicitly unbound action must produce zero active bindings"
    );

    let bcast_chords: Vec<&str> = resolved
        .iter()
        .filter(|(id, _, _)| id == "broadcast.toggle")
        .map(|(_, c, _)| c.as_str())
        .collect();
    assert_eq!(bcast_chords, vec!["ctrl-alt-m"]);
}

#[test]
fn default_keybindings_across_core_and_builtin_plugins_have_zero_conflicts() {
    use pawsh_plugin_api::KeybindingSpec;

    let mut reg = CommandRegistry::new();
    register_core_commands(&mut reg);

    // Complete set of built-in plugin default shortcuts across all 22 built-in plugins
    // (post Wave 2 conflict resolution: broadcast -> ctrl-alt-b, tabs.toggle_sidebar ->
    // alt-shift-b, sftp -> ctrl-alt-e, core.reopen_closed_tab -> alt-shift-t on Win/Linux).
    let plugin_bindings: &[(&str, &str, &[(&str, &str)])] = &[
        (
            "ssh.toggle_sidebar",
            "pawsh.ssh",
            &[("cmd-b", "ctrl-shift-b")],
        ),
        (
            "ssh.quick_connect",
            "pawsh.ssh",
            &[("cmd-shift-h", "ctrl-shift-h")],
        ),
        (
            "ssh.reconnect",
            "pawsh.ssh",
            &[("cmd-shift-r", "ctrl-shift-r")],
        ),
        (
            "broadcast.toggle",
            "pawsh.broadcast",
            &[("cmd-shift-b", "ctrl-alt-b")],
        ),
        (
            "tabs.toggle_sidebar",
            "pawsh.tabs",
            &[("cmd-alt-b", "alt-shift-b")],
        ),
        (
            "tabs.pin_active",
            "pawsh.tabs",
            &[("alt-shift-p", "alt-shift-p")],
        ),
        (
            "sftp.toggle_drawer",
            "pawsh.sftp",
            &[("cmd-shift-e", "ctrl-alt-e")],
        ),
        (
            "split.right",
            "pawsh.split_panes",
            &[("cmd-d", "ctrl-shift-d")],
        ),
        (
            "split.down",
            "pawsh.split_panes",
            &[("cmd-shift-d", "ctrl-shift-e")],
        ),
        (
            "split.toggle_zoom",
            "pawsh.split_panes",
            &[("cmd-shift-enter", "ctrl-shift-enter")],
        ),
        (
            "split.close_pane",
            "pawsh.split_panes",
            &[("cmd-w", "ctrl-shift-w")],
        ),
        (
            "split.focus_next",
            "pawsh.split_panes",
            &[("cmd-alt-right", "ctrl-alt-right")],
        ),
        (
            "split.focus_prev",
            "pawsh.split_panes",
            &[("cmd-alt-left", "ctrl-alt-left")],
        ),
        (
            "pawsh.split_panes.focus_up",
            "pawsh.split_panes",
            &[("ctrl-shift-up", "ctrl-shift-up")],
        ),
        (
            "pawsh.split_panes.focus_down",
            "pawsh.split_panes",
            &[("ctrl-shift-down", "ctrl-shift-down")],
        ),
        (
            "pawsh.split_panes.focus_left",
            "pawsh.split_panes",
            &[("ctrl-shift-left", "ctrl-shift-left")],
        ),
        (
            "pawsh.split_panes.focus_right",
            "pawsh.split_panes",
            &[("ctrl-shift-right", "ctrl-shift-right")],
        ),
        (
            "pawsh.split_panes.resize_up",
            "pawsh.split_panes",
            &[("alt-shift-up", "alt-shift-up")],
        ),
        (
            "pawsh.split_panes.resize_down",
            "pawsh.split_panes",
            &[("alt-shift-down", "alt-shift-down")],
        ),
        (
            "pawsh.split_panes.resize_left",
            "pawsh.split_panes",
            &[("alt-shift-left", "alt-shift-left")],
        ),
        (
            "pawsh.split_panes.resize_right",
            "pawsh.split_panes",
            &[("alt-shift-right", "alt-shift-right")],
        ),
        (
            "pawsh.split_panes.equalize",
            "pawsh.split_panes",
            &[("cmd-alt-=", "ctrl-alt-=")],
        ),
        (
            "pawsh.split_panes.swap_next",
            "pawsh.split_panes",
            &[("cmd-alt-s", "ctrl-alt-s")],
        ),
        (
            "pawsh.split_panes.swap_up",
            "pawsh.split_panes",
            &[("cmd-alt-shift-up", "ctrl-alt-shift-up")],
        ),
        (
            "pawsh.split_panes.swap_down",
            "pawsh.split_panes",
            &[("cmd-alt-shift-down", "ctrl-alt-shift-down")],
        ),
        (
            "pawsh.split_panes.swap_left",
            "pawsh.split_panes",
            &[("cmd-alt-shift-left", "ctrl-alt-shift-left")],
        ),
        (
            "pawsh.split_panes.swap_right",
            "pawsh.split_panes",
            &[("cmd-alt-shift-right", "ctrl-alt-shift-right")],
        ),
        (
            "pawsh.split_panes.break_to_tab",
            "pawsh.split_panes",
            &[("cmd-alt-shift-t", "ctrl-alt-shift-t")],
        ),
        (
            "command_palette.open",
            "pawsh.command_palette",
            &[("cmd-k", "ctrl-shift-k"), ("cmd-shift-p", "ctrl-shift-p")],
        ),
        (
            "intellisense.trigger",
            "pawsh.intellisense",
            &[("ctrl-space", "ctrl-space")],
        ),
        ("search.open", "pawsh.search", &[("cmd-f", "ctrl-shift-f")]),
        ("search.next", "pawsh.search", &[("cmd-g", "f3")]),
        (
            "search.prev",
            "pawsh.search",
            &[("cmd-shift-g", "shift-f3")],
        ),
        (
            "themes.quick_switch",
            "pawsh.themes",
            &[("cmd-alt-t", "ctrl-alt-t")],
        ),
        (
            "window_effects.toggle",
            "pawsh.window_effects",
            &[("cmd-alt-u", "ctrl-alt-u")],
        ),
        (
            "shortcuts_hud.toggle",
            "pawsh.shortcuts_hud",
            &[("cmd-/", "ctrl-alt-/")],
        ),
        // Wave 3a plugins
        (
            "pawsh.snippets.toggle_drawer",
            "pawsh.snippets",
            &[("cmd-shift-s", "ctrl-shift-s")],
        ),
        (
            "pawsh.snippets.quick_run",
            "pawsh.snippets",
            &[("cmd-alt-k", "ctrl-alt-k")],
        ),
        (
            "pawsh.triggers.open_settings",
            "pawsh.triggers",
            &[("cmd-alt-g", "ctrl-alt-g")],
        ),
        (
            "pawsh.recorder.toggle_recording",
            "pawsh.recorder",
            &[("cmd-alt-r", "ctrl-alt-r")],
        ),
        (
            "pawsh.recorder.open_replay",
            "pawsh.recorder",
            &[("cmd-alt-shift-r", "ctrl-alt-shift-r")],
        ),
        (
            "pawsh.ai.generate_command",
            "pawsh.ai",
            &[("cmd-alt-i", "ctrl-alt-i")],
        ),
        (
            "pawsh.ai.explain_failed_command",
            "pawsh.ai",
            &[("cmd-alt-shift-i", "ctrl-alt-shift-i")],
        ),
        (
            "pawsh.containers.toggle_drawer",
            "pawsh.containers",
            &[("cmd-alt-d", "ctrl-alt-d")],
        ),
        (
            "pawsh.mosh.open_connect",
            "pawsh.mosh",
            &[("cmd-alt-m", "ctrl-alt-m")],
        ),
        (
            "pawsh.mux.open_panel",
            "pawsh.mux",
            &[("cmd-alt-x", "ctrl-alt-x")],
        ),
        (
            "pawsh.vnc.open_connect",
            "pawsh.vnc",
            &[("cmd-alt-v", "ctrl-alt-v")],
        ),
        (
            "pawsh.rdp.open_connect",
            "pawsh.rdp",
            &[("cmd-alt-y", "ctrl-alt-y")],
        ),
    ];
    for (id, owner, chords) in plugin_bindings {
        let mut spec = CommandSpec::new(*id, *owner, *id);
        for (mac, other) in *chords {
            spec = spec.with_keybinding(KeybindingSpec::new(mac, other));
        }
        reg.register(spec);
    }

    let overrides = KeybindingsConfig::new();
    for platform in [KeybindingPlatform::Other, KeybindingPlatform::MacOs] {
        let core_entries = core_default_keybinding_entries(true, platform);
        let conflicts = reg.detect_keybinding_conflicts(&overrides, &core_entries, platform);
        assert!(
            conflicts.is_empty(),
            "expected zero default keybinding conflicts on {platform:?}, got: {conflicts:#?}"
        );
    }
}

#[test]
fn cross_window_tab_command_ids_roundtrip_full_uuids() {
    let win_id = WindowId::new();
    let tab_id = TabId::new();
    let target_tab_id = TabId::new();

    let detach_cmd = format!("core.tabs.detach:{tab_id}");
    let parsed_detach: TabId = serde_json::from_value(serde_json::Value::String(
        detach_cmd["core.tabs.detach:".len()..].to_string(),
    ))
    .expect("detach tab uuid parses losslessly");
    assert_eq!(parsed_detach, tab_id);

    let adopt_cmd = format!("core.tabs.adopt:{win_id}:{tab_id}:{target_tab_id}:1");
    let parts: Vec<&str> = adopt_cmd["core.tabs.adopt:".len()..].split(':').collect();
    assert_eq!(parts.len(), 4);
    assert_eq!(
        serde_json::from_value::<WindowId>(serde_json::Value::String(parts[0].to_string()))
            .unwrap(),
        win_id
    );
    assert_eq!(
        serde_json::from_value::<TabId>(serde_json::Value::String(parts[1].to_string())).unwrap(),
        tab_id
    );
    assert_eq!(
        serde_json::from_value::<TabId>(serde_json::Value::String(parts[2].to_string())).unwrap(),
        target_tab_id
    );
    assert_eq!(parts[3], "1");
}

#[test]
fn spatial_split_pane_layout_operations_and_break_to_tab_work() {
    use pawsh_core::{PaneId, SessionId};

    let p1 = PaneId::new();
    let s1 = SessionId::new();
    let p2 = PaneId::new();
    let s2 = SessionId::new();
    let p3 = PaneId::new();
    let s3 = SessionId::new();

    let mut tree = pawsh_core::LayoutNode::leaf(p1, s1);
    assert!(tree.split_pane(p1, SplitDirection::Horizontal, p2, s2));
    assert!(tree.split_pane(p2, SplitDirection::Vertical, p3, s3));

    // Spatial focus navigation
    assert_eq!(
        tree.neighbor_in_direction(p1, SpatialDirection::Right),
        Some(p2)
    );
    assert_eq!(
        tree.neighbor_in_direction(p2, SpatialDirection::Down),
        Some(p3)
    );
    assert_eq!(
        tree.neighbor_in_direction(p3, SpatialDirection::Left),
        Some(p1)
    );

    // Resize + equalize
    assert!(tree.resize_pane(p1, SpatialDirection::Right, 0.1));
    tree.equalize();

    // Swap panes preserves pane set
    assert!(tree.swap_panes(p1, p3));
    assert_eq!(tree.pane_count(), 3);

    // Break pane to tab extracts the pane and leaves a valid sibling tree
    let (extracted, remaining) = tree.extract_pane(p2).expect("p2 extracts cleanly");
    assert_eq!(extracted.pane_id, p2);
    assert_eq!(extracted.session_id, s2);
    assert_eq!(remaining.expect("remaining sibling tree").pane_count(), 2);
}

#[test]
fn prompt_action_keybindings_avoid_select_all_and_split_pane_conflicts_and_support_custom_rebind() {
    let mut reg = CommandRegistry::new();
    register_core_commands(&mut reg);

    let overrides = KeybindingsConfig::new();
    let mac =
        resolve_effective_bindings_for_platform(&reg, &overrides, None, KeybindingPlatform::MacOs);
    let other =
        resolve_effective_bindings_for_platform(&reg, &overrides, None, KeybindingPlatform::Other);

    let find_chords = |list: &[(String, String, Option<String>)], id: &str| -> Vec<String> {
        list.iter()
            .filter(|(aid, _, _)| aid == id)
            .map(|(_, c, _)| c.clone())
            .collect()
    };

    assert_eq!(find_chords(&mac, "core.prev_prompt"), vec!["cmd-up"]);
    assert_eq!(find_chords(&mac, "core.next_prompt"), vec!["cmd-down"]);
    assert_eq!(
        find_chords(&mac, "core.select_last_output"),
        vec!["cmd-alt-a"]
    );
    assert_eq!(find_chords(&mac, "core.select_all"), vec!["cmd-shift-a"]);

    assert_eq!(find_chords(&other, "core.prev_prompt"), vec!["ctrl-alt-up"]);
    assert_eq!(
        find_chords(&other, "core.next_prompt"),
        vec!["ctrl-alt-down"]
    );
    assert_eq!(
        find_chords(&other, "core.select_last_output"),
        vec!["ctrl-alt-a"]
    );
    assert_eq!(find_chords(&other, "core.select_all"), vec!["ctrl-shift-a"]);

    // Copy/rerun prompt actions start unbound and accept user overrides cleanly.
    for id in [
        "core.copy_last_output",
        "core.copy_last_command",
        "core.rerun_last_command",
    ] {
        assert_eq!(find_chords(&mac, id), Vec::<String>::new());
        assert_eq!(find_chords(&other, id), Vec::<String>::new());
    }

    let mut custom = KeybindingsConfig::new();
    custom.bind("core.copy_last_output", "cmd-alt-o");
    custom.bind("core.copy_last_command", "cmd-alt-c");
    custom.bind("core.rerun_last_command", "cmd-alt-enter");
    let mac_custom =
        resolve_effective_bindings_for_platform(&reg, &custom, None, KeybindingPlatform::MacOs);
    assert_eq!(
        find_chords(&mac_custom, "core.copy_last_output"),
        vec!["cmd-alt-o"]
    );
    assert_eq!(
        find_chords(&mac_custom, "core.copy_last_command"),
        vec!["cmd-alt-c"]
    );
    assert_eq!(
        find_chords(&mac_custom, "core.rerun_last_command"),
        vec!["cmd-alt-enter"]
    );

    // Core-only conflict check (`split_close_active = false` and `true`).
    for split_active in [false, true] {
        for platform in [KeybindingPlatform::MacOs, KeybindingPlatform::Other] {
            let core_entries = core_default_keybinding_entries(split_active, platform);
            let conflicts = reg.detect_keybinding_conflicts(&overrides, &core_entries, platform);
            assert!(
                conflicts.is_empty(),
                "expected zero Core conflicts (split_active={split_active}, {platform:?}): {conflicts:#?}"
            );
        }
    }

    // Rerun byte encoder strips trailing CR/LF and appends a single `\r`.
    assert_eq!(encode_rerun_command_bytes("cargo test"), b"cargo test\r");
    assert_eq!(encode_rerun_command_bytes("echo hi\r\n"), b"echo hi\r");
}

struct RecordingTransport {
    session_id: pawsh_core::SessionId,
    target: pawsh_core::SessionTarget,
    out_rx: parking_lot::Mutex<Option<tokio::sync::mpsc::Receiver<bytes::Bytes>>>,
    ctrl_rx: parking_lot::Mutex<
        Option<tokio::sync::mpsc::UnboundedReceiver<pawsh_core::SessionControlEvent>>,
    >,
    written: std::sync::Arc<parking_lot::Mutex<Vec<Vec<u8>>>>,
    write_notify: std::sync::Arc<tokio::sync::Notify>,
}

impl pawsh_core::SessionTransport for RecordingTransport {
    fn session_id(&self) -> pawsh_core::SessionId {
        self.session_id
    }

    fn target(&self) -> &pawsh_core::SessionTarget {
        &self.target
    }

    fn start<'life0, 'async_trait>(
        &'life0 mut self,
        _initial_size: pawsh_core::TerminalSize,
    ) -> std::pin::Pin<
        Box<
            dyn Future<Output = Result<pawsh_core::TransportStreams, pawsh_core::TransportError>>
                + Send
                + 'async_trait,
        >,
    >
    where
        'life0: 'async_trait,
        Self: 'async_trait,
    {
        let out = self.out_rx.lock().take();
        let ctrl = self.ctrl_rx.lock().take();
        Box::pin(async move {
            Ok(pawsh_core::TransportStreams {
                output_rx: out.expect("output_rx once"),
                control_rx: ctrl.expect("control_rx once"),
            })
        })
    }

    fn write<'life0, 'life1, 'async_trait>(
        &'life0 self,
        data: &'life1 [u8],
    ) -> std::pin::Pin<
        Box<dyn Future<Output = Result<(), pawsh_core::TransportError>> + Send + 'async_trait>,
    >
    where
        'life0: 'async_trait,
        'life1: 'async_trait,
        Self: 'async_trait,
    {
        self.written.lock().push(data.to_vec());
        self.write_notify.notify_waiters();
        Box::pin(async { Ok(()) })
    }

    fn resize<'life0, 'async_trait>(
        &'life0 self,
        _size: pawsh_core::TerminalSize,
    ) -> std::pin::Pin<
        Box<dyn Future<Output = Result<(), pawsh_core::TransportError>> + Send + 'async_trait>,
    >
    where
        'life0: 'async_trait,
        Self: 'async_trait,
    {
        Box::pin(async { Ok(()) })
    }

    fn close<'life0, 'async_trait>(
        &'life0 self,
    ) -> std::pin::Pin<
        Box<dyn Future<Output = Result<(), pawsh_core::TransportError>> + Send + 'async_trait>,
    >
    where
        'life0: 'async_trait,
        Self: 'async_trait,
    {
        Box::pin(async { Ok(()) })
    }
}

struct RecordingWorkerFixture {
    worker: pawsh_term::worker::SessionWorkerHandle,
    dirty_notify: std::sync::Arc<tokio::sync::Notify>,
    written: std::sync::Arc<parking_lot::Mutex<Vec<Vec<u8>>>>,
    write_notify: std::sync::Arc<tokio::sync::Notify>,
    _out_tx: tokio::sync::mpsc::Sender<bytes::Bytes>,
}

fn spawn_recording_worker(
    rt: &tokio::runtime::Runtime,
    session_id: pawsh_core::SessionId,
    target: pawsh_core::SessionTarget,
    rows: u16,
) -> RecordingWorkerFixture {
    let (out_tx, out_rx) = tokio::sync::mpsc::channel(16);
    let (_ctrl_tx, ctrl_rx) = tokio::sync::mpsc::unbounded_channel();
    let written = std::sync::Arc::new(parking_lot::Mutex::new(Vec::new()));
    let write_notify = std::sync::Arc::new(tokio::sync::Notify::new());
    let transport = Box::new(RecordingTransport {
        session_id,
        target,
        out_rx: parking_lot::Mutex::new(Some(out_rx)),
        ctrl_rx: parking_lot::Mutex::new(Some(ctrl_rx)),
        written: std::sync::Arc::clone(&written),
        write_notify: std::sync::Arc::clone(&write_notify),
    });
    let (event_tx, _event_rx) = tokio::sync::mpsc::unbounded_channel();
    let dirty_notify = std::sync::Arc::new(tokio::sync::Notify::new());
    let dn_clone = std::sync::Arc::clone(&dirty_notify);
    let worker = pawsh_term::worker::SessionWorkerHandle::spawn(
        rt.handle(),
        session_id,
        transport,
        pawsh_term::WorkerConfig {
            initial_size: pawsh_core::TerminalSize::new(60, rows),
            ..pawsh_term::WorkerConfig::default()
        },
        std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0)),
        std::sync::Arc::new(move || dn_clone.notify_one()),
        event_tx,
    );
    RecordingWorkerFixture {
        worker,
        dirty_notify,
        written,
        write_notify,
        _out_tx: out_tx,
    }
}

fn feed_osc133_cmd_bytes(
    eng: &mut pawsh_term::TerminalEngine,
    cmd: &str,
    out_lines: &[&str],
    exit: i32,
) {
    eng.process_bytes(b"\x1b]133;A\x07$ \x1b]133;B\x07");
    eng.process_bytes(cmd.as_bytes());
    eng.process_bytes(b"\r\n\x1b]133;C\x07");
    for line in out_lines {
        eng.process_bytes(line.as_bytes());
        eng.process_bytes(b"\r\n");
    }
    eng.process_bytes(format!("\x1b]133;D;{exit}\x07").as_bytes());
}

fn wait_for_written_count(
    rt: &tokio::runtime::Runtime,
    written: &std::sync::Arc<parking_lot::Mutex<Vec<Vec<u8>>>>,
    notify: &std::sync::Arc<tokio::sync::Notify>,
    expected_len: usize,
) -> Vec<Vec<u8>> {
    rt.block_on(async {
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(2);
        loop {
            let notified = notify.notified();
            {
                let guard = written.lock();
                if guard.len() >= expected_len {
                    return guard.clone();
                }
            }
            if tokio::time::timeout_at(deadline, notified).await.is_err() {
                return written.lock().clone();
            }
        }
    })
}

#[gpui_kit::test]
fn prompt_nav_and_command_actions_work_end_to_end_in_core_workbench(
    cx: &mut gpui_kit::TestAppContext,
) {
    use crate::workbench::PawshWorkbench;
    use gpui_kit::{px, size};
    use pawsh_plugin_api::HostAction;

    crate::i18n::init_app_i18n(Some(pawsh_core::Locale::En));

    let mut ids = None;
    let win = cx.open_window(size(px(900.0), px(600.0)), |window, cx| {
        let (wb, p1, s1, p2, s2) = PawshWorkbench::new_split_for_test(window, cx);
        ids = Some((p1, s1, p2, s2));
        wb
    });
    let (_p1, _s1, pane_2, session_2) = ids.expect("split pane IDs");
    cx.run_until_parked();

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .expect("tokio runtime");
    let target = pawsh_core::SessionTarget::local(&pawsh_core::LocalShellConfig::default());
    let RecordingWorkerFixture {
        worker,
        dirty_notify,
        written,
        write_notify,
        _out_tx,
    } = spawn_recording_worker(&rt, session_2, target, 5);

    worker.with_engine(|eng| {
        let first_out: Vec<String> = (0..22).map(|i| format!("first-{i:02}")).collect();
        let first_refs: Vec<&str> = first_out.iter().map(String::as_str).collect();
        let second_out: Vec<String> = (0..22).map(|i| format!("second-{i:02}")).collect();
        let second_refs: Vec<&str> = second_out.iter().map(String::as_str).collect();
        feed_osc133_cmd_bytes(eng, "echo first", &first_refs, 0);
        feed_osc133_cmd_bytes(eng, "echo second", &second_refs, 0);
        feed_osc133_cmd_bytes(eng, "cargo check", &["Checking pawsh", "Finished dev"], 0);
        eng.process_bytes(b"\x1b]133;A\x07$ \x1b]133;B\x07");
    });

    win.update(cx, |wb, _, cx| {
        let slot = std::sync::Arc::new(parking_lot::RwLock::new(std::sync::Arc::clone(
            &dirty_notify,
        )));
        wb.sessions.manager.adopt_session(
            session_2,
            worker.clone(),
            slot,
            std::sync::Arc::clone(&dirty_notify),
        );
        let entity = wb.sessions.pane_views[&pane_2].clone();
        entity.update(cx, |pane, cx| {
            pane.bind_worker(worker.clone(), std::sync::Arc::clone(&dirty_notify), cx);
            pane.refresh_snapshot_from_worker(cx);
        });
    })
    .unwrap();
    cx.run_until_parked();

    // 1. core.prev_prompt jumps up into scrollback; core.next_prompt returns to live bottom.
    win.update(cx, |wb, window, cx| {
        wb.dispatch_host_action(
            HostAction::invoke_command(CommandId::from("core.prev_prompt")),
            window,
            cx,
        );
    })
    .unwrap();
    let offset_after_prev = worker.latest_snapshot().display_offset;
    assert!(
        offset_after_prev > 0,
        "core.prev_prompt must scroll viewport up to previous prompt"
    );

    win.update(cx, |wb, window, cx| {
        wb.dispatch_host_action(
            HostAction::invoke_command(CommandId::from("core.next_prompt")),
            window,
            cx,
        );
    })
    .unwrap();
    assert!(
        worker.latest_snapshot().display_offset < offset_after_prev,
        "core.next_prompt must advance toward newer prompts/bottom"
    );

    // 2. core.select_last_output selects exact C..D output range of `cargo check`.
    win.update(cx, |wb, window, cx| {
        wb.dispatch_host_action(
            HostAction::invoke_command(CommandId::from("core.select_last_output")),
            window,
            cx,
        );
    })
    .unwrap();
    let selected = worker.with_engine(|eng| eng.selected_text());
    assert_eq!(selected.as_deref(), Some("Checking pawsh\nFinished dev"));

    // 3. core.copy_last_output copies output + shows confirmation notice.
    win.update(cx, |wb, window, cx| {
        wb.dispatch_host_action(
            HostAction::invoke_command(CommandId::from("core.copy_last_output")),
            window,
            cx,
        );
        assert!(wb.state.active_notice.as_ref().is_some_and(|n| {
            n.notice.message.contains("Copied last command output")
                || n.notice.message.contains("已复制上一条命令的输出")
        }));
    })
    .unwrap();
    assert_eq!(
        cx.read_from_clipboard().and_then(|c| c.text()).as_deref(),
        Some("Checking pawsh\nFinished dev")
    );

    // 4. core.copy_last_command copies exact B..C command text.
    win.update(cx, |wb, window, cx| {
        wb.dispatch_host_action(
            HostAction::invoke_command(CommandId::from("core.copy_last_command")),
            window,
            cx,
        );
    })
    .unwrap();
    assert_eq!(
        cx.read_from_clipboard().and_then(|c| c.text()).as_deref(),
        Some("cargo check")
    );

    // 5. core.rerun_last_command dispatches cleanly when no command guard blocks it.
    win.update(cx, |wb, window, cx| {
        wb.dispatch_host_action(
            HostAction::invoke_command(CommandId::from("core.rerun_last_command")),
            window,
            cx,
        );
    })
    .unwrap();
    let sent = wait_for_written_count(&rt, &written, &write_notify, 1);
    assert_eq!(sent, vec![b"cargo check\r".to_vec()]);

    // 6. Entering alt-screen prevents core.rerun_last_command from injecting into TUI apps.
    worker.with_engine(|eng| eng.process_bytes(b"\x1b[?1049h"));
    win.update(cx, |wb, window, cx| {
        let entity = wb.sessions.pane_views[&pane_2].clone();
        entity.update(cx, TerminalPaneView::refresh_snapshot_from_worker);
        wb.dispatch_host_action(
            HostAction::invoke_command(CommandId::from("core.rerun_last_command")),
            window,
            cx,
        );
        assert!(wb.state.active_notice.as_ref().is_some_and(|n| {
            n.notice.message.contains("full-screen")
                || n.notice.message.contains("全屏终端应用中无法重新执行命令")
        }));
    })
    .unwrap();
    assert_eq!(
        written.lock().len(),
        1,
        "alt-screen must block rerun writes"
    );
}

#[cfg(not(feature = "plugin-env-isolation"))]
struct CoreTestGuardPlugin;

#[cfg(not(feature = "plugin-env-isolation"))]
impl pawsh_plugin_api::PawshPlugin for CoreTestGuardPlugin {
    fn manifest(&self) -> pawsh_plugin_api::PluginManifest {
        pawsh_plugin_api::PluginManifest {
            id: pawsh_core::PluginId::from("test.guard"),
            name: "Test Guard",
            version: "0.1.0",
            description: "Test command guard",
            author: "Pawsh",
            category: pawsh_plugin_api::PluginCategory::Appearance,
            capabilities: pawsh_plugin_api::PluginCapabilities::SESSION_HOOKS,
            optional_dependencies: &[],
            enabled_by_default: true,
        }
    }

    fn activate(
        &mut self,
        ctx: &mut pawsh_plugin_api::PluginActivateContext<'_>,
    ) -> pawsh_plugin_api::PluginResult<()> {
        ctx.subscribe_hooks(HookFlags::ON_COMMAND_INTERCEPT)
    }

    fn before_command_execute(
        &self,
        ctx: &pawsh_plugin_api::CommandExecutionContext,
    ) -> pawsh_plugin_api::CommandInterceptDecision {
        let is_prod = ctx
            .env_tag
            .as_deref()
            .is_some_and(|t| t.eq_ignore_ascii_case("prod"));
        if is_prod && (ctx.command.contains("rm -rf") || ctx.command.contains("kubectl delete")) {
            pawsh_plugin_api::CommandInterceptDecision::Confirm {
                rule_id: "test-prod-danger".to_string(),
                reason: "Destructive command in PROD".to_string(),
                matched_pattern: Some("rm -rf / kubectl delete".to_string()),
                severity: pawsh_plugin_api::GuardSeverity::Critical,
                require_typed_confirmation: None,
            }
        } else {
            pawsh_plugin_api::CommandInterceptDecision::Allow
        }
    }
}

#[gpui_kit::test]
fn rerun_last_command_and_command_block_rerun_enforce_env_isolation_command_guard(
    cx: &mut gpui_kit::TestAppContext,
) {
    use crate::workbench::PawshWorkbench;
    use crate::workbench::command_guard::CommandGuardAction;
    use gpui_kit::{px, size};
    use pawsh_plugin_api::{HostAction, PluginsConfig};

    crate::i18n::init_app_i18n(Some(pawsh_core::Locale::En));

    let mut ids = None;
    let win = cx.open_window(size(px(900.0), px(600.0)), |window, cx| {
        let (wb, p1, s1, p2, s2) = PawshWorkbench::new_split_for_test(window, cx);
        ids = Some((p1, s1, p2, s2));
        wb
    });
    let (_p1, _s1, pane_2, session_2) = ids.expect("split pane IDs");
    cx.run_until_parked();

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .expect("tokio runtime");
    let mut prod_target =
        pawsh_core::SessionTarget::local(&pawsh_core::LocalShellConfig::default());
    prod_target.env_tag = Some("prod".to_string());
    let RecordingWorkerFixture {
        worker,
        dirty_notify,
        written,
        write_notify,
        _out_tx,
    } = spawn_recording_worker(&rt, session_2, prod_target.clone(), 8);

    worker.with_engine(|eng| {
        feed_osc133_cmd_bytes(eng, "rm -rf /var/data", &["deleted"], 0);
        feed_osc133_cmd_bytes(eng, "ls -la", &["total 0"], 0);
        feed_osc133_cmd_bytes(eng, "kubectl delete namespace prod", &["deleted"], 0);
        eng.process_bytes(b"\x1b]133;A\x07$ \x1b]133;B\x07");
    });
    let block_rm = worker.with_engine(|eng| eng.command_blocks()[0].id);
    let block_ls = worker.with_engine(|eng| eng.command_blocks()[1].id);

    let guard_plugin_id: pawsh_core::PluginId = win
        .update(cx, |wb, window, cx| {
            let slot = std::sync::Arc::new(parking_lot::RwLock::new(std::sync::Arc::clone(
                &dirty_notify,
            )));
            wb.sessions.manager.adopt_session(
                session_2,
                worker.clone(),
                slot,
                std::sync::Arc::clone(&dirty_notify),
            );
            if let Some(meta) = wb.state.sessions.get_mut(&session_2) {
                meta.target = prod_target.clone();
            }
            let entity = wb.sessions.pane_views[&pane_2].clone();
            entity.update(cx, |pane, cx| {
                pane.bind_worker(worker.clone(), std::sync::Arc::clone(&dirty_notify), cx);
                pane.refresh_snapshot_from_worker(cx);
            });

            #[cfg(feature = "plugin-env-isolation")]
            {
                let (domain, ui) = pawsh_plugin_env_isolation::create_plugin();
                let pid = wb
                    .services
                    .plugin_host
                    .register(domain)
                    .expect("register env_isolation");
                wb.services
                    .plugin_host
                    .activate_plugin(&pid, &PluginsConfig::default(), std::path::Path::new("."))
                    .expect("activate env_isolation");
                wb.services.ui_extensions.register(ui);
                let _ = wb.services.ui_extensions.activate(
                    &pid,
                    None,
                    std::path::Path::new("."),
                    window,
                    cx,
                );
                pid
            }
            #[cfg(not(feature = "plugin-env-isolation"))]
            {
                let _ = window;
                let pid = wb
                    .services
                    .plugin_host
                    .register(Box::new(CoreTestGuardPlugin))
                    .expect("register test guard");
                wb.services
                    .plugin_host
                    .activate_plugin(&pid, &PluginsConfig::default(), std::path::Path::new("."))
                    .expect("activate test guard");
                pid
            }
        })
        .unwrap();

    // 1. `core.rerun_last_command` on dangerous `kubectl delete namespace prod` MUST open modal
    //    and send ZERO bytes until confirmed.
    win.update(cx, |wb, window, cx| {
        wb.dispatch_host_action(
            HostAction::invoke_command(CommandId::from("core.rerun_last_command")),
            window,
            cx,
        );
        let pending = wb
            .overlays
            .command_guard_pending
            .as_ref()
            .expect("dangerous rerun_last_command must open command guard modal");
        assert_eq!(pending.command, "kubectl delete namespace prod");
        assert!(!pending.command_already_on_prompt);
    })
    .unwrap();
    assert!(
        written.lock().is_empty(),
        "guard interception must write ZERO bytes before operator confirmation"
    );

    // Cancelling (even CancelAndClearLine) must NOT send Ctrl+U or command bytes.
    win.update(cx, |wb, window, cx| {
        wb.handle_command_guard_action(CommandGuardAction::CancelAndClearLine, window, cx);
        assert!(wb.overlays.command_guard_pending.is_none());
    })
    .unwrap();
    assert!(
        written.lock().is_empty(),
        "cancelling guarded rerun must leave zero bytes sent"
    );

    // 2. Command-Block overlay Rerun (`HostAction::RerunCommandBlock`) on `rm -rf /var/data`
    //    MUST ALSO trigger the exact same command guard!
    win.update(cx, |wb, window, cx| {
        wb.dispatch_host_action(
            HostAction::RerunCommandBlock {
                session_id: session_2,
                block_id: block_rm,
            },
            window,
            cx,
        );
        let pending = wb
            .overlays
            .command_guard_pending
            .as_ref()
            .expect("command-block Rerun on dangerous PROD command must open guard modal");
        assert_eq!(pending.command, "rm -rf /var/data");
        assert!(!pending.command_already_on_prompt);
    })
    .unwrap();
    assert_eq!(*written.lock(), Vec::<Vec<u8>>::new());

    // Explicitly confirming Execute dispatches the exact rerun bytes!
    win.update(cx, |wb, window, cx| {
        wb.handle_command_guard_action(CommandGuardAction::Execute, window, cx);
        assert!(wb.overlays.command_guard_pending.is_none());
    })
    .unwrap();
    let after_confirm = wait_for_written_count(&rt, &written, &write_notify, 1);
    assert_eq!(after_confirm, vec![b"rm -rf /var/data\r".to_vec()]);

    // 3. Safe command (`ls -la`) in PROD passes straight through without modal friction.
    win.update(cx, |wb, window, cx| {
        wb.dispatch_host_action(
            HostAction::RerunCommandBlock {
                session_id: session_2,
                block_id: block_ls,
            },
            window,
            cx,
        );
        assert!(wb.overlays.command_guard_pending.is_none());
    })
    .unwrap();
    let after_safe = wait_for_written_count(&rt, &written, &write_notify, 2);
    assert_eq!(after_safe[1], b"ls -la\r");

    // 3b. Runbook step execution (`HostAction::ExecuteGuardedCommand`) on a dangerous PROD
    //     command MUST trigger the exact same command guard and send zero bytes until confirmed!
    win.update(cx, |wb, window, cx| {
        wb.dispatch_host_action(
            HostAction::ExecuteGuardedCommand {
                session_id: session_2,
                command: "rm -rf /var/data".to_string(),
            },
            window,
            cx,
        );
        let pending = wb
            .overlays
            .command_guard_pending
            .as_ref()
            .expect("ExecuteGuardedCommand on dangerous PROD command must open guard modal");
        assert_eq!(pending.command, "rm -rf /var/data");
        assert!(!pending.command_already_on_prompt);
    })
    .unwrap();
    assert_eq!(written.lock().len(), 2);
    win.update(cx, |wb, window, cx| {
        wb.handle_command_guard_action(CommandGuardAction::Cancel, window, cx);
        assert!(wb.overlays.command_guard_pending.is_none());
    })
    .unwrap();
    assert_eq!(written.lock().len(), 2);

    // 4. Deactivating the guard plugin lets dangerous reruns dispatch cleanly with zero modal.
    win.update(cx, |wb, window, cx| {
        wb.services
            .plugin_host
            .deactivate_plugin(&guard_plugin_id)
            .expect("deactivate guard");
        let _ = wb
            .services
            .ui_extensions
            .deactivate(&guard_plugin_id, window, cx);
        wb.dispatch_host_action(
            HostAction::RerunCommandBlock {
                session_id: session_2,
                block_id: block_rm,
            },
            window,
            cx,
        );
        assert!(wb.overlays.command_guard_pending.is_none());
    })
    .unwrap();
    let after_disabled = wait_for_written_count(&rt, &written, &write_notify, 3);
    assert_eq!(after_disabled[2], b"rm -rf /var/data\r");
}
