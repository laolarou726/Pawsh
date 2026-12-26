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
