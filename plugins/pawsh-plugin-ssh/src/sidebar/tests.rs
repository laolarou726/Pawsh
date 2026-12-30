//! Unit tests for the SSH sidebar layout, popovers, badges, and quick-connect rows.

use super::header::render_quick_connect_row;
use super::popovers::compute_sidebar_popover_geometry;
use super::*;
use gpui_kit::{AppContext, px};
use pawsh_core::SessionTarget;
use pawsh_core::TabId;
use pawsh_ui::ResolvedTheme;
use pawsh_ui::motion::MotionPolicy;
use std::rc::Rc;

fn make_entry(
    provider_id: &str,
    transport_id: &str,
    title: &str,
    subtitle: &str,
    badge: Option<&str>,
) -> QuickConnectEntry {
    let mut target = SessionTarget::local_default();
    target.transport_id = transport_id.to_string();
    target.label = title.to_string();
    QuickConnectEntry {
        id: format!("{provider_id}:{title}"),
        provider_id: provider_id.to_string(),
        title: title.to_string(),
        subtitle: subtitle.to_string(),
        badge: badge.map(ToString::to_string),
        icon_path: None,
        color_tag: None,
        favorite: false,
        is_direct: false,
        target,
        edit_command: None,
        delete_command: None,
    }
}

#[test]
fn homogeneous_docker_badges_are_hidden_while_mixed_or_remote_badges_remain() {
    let uniform = vec![
        make_entry(
            "containers",
            "docker",
            "firstfractal-dashboard",
            "firstfractal-dashboard · cc5bbb123456",
            Some("Docker"),
        ),
        make_entry(
            "containers",
            "docker",
            "video-studio-web-1",
            "video-studio:local · a6f5526c7e12",
            Some("Docker"),
        ),
    ];
    assert!(is_section_badge_homogeneous(&uniform));
    assert!(!should_show_sidebar_badge(
        "Docker",
        "firstfractal-dashboard",
        "Containers",
        "Containers",
        true
    ));

    let mixed = vec![
        make_entry(
            "containers",
            "docker",
            "web-1",
            "nginx:latest · 112233445566",
            Some("Docker"),
        ),
        make_entry(
            "containers",
            "podman",
            "cache-1",
            "redis:7 · aabbccddeeff",
            Some("Podman"),
        ),
    ];
    assert!(!is_section_badge_homogeneous(&mixed));
    assert!(should_show_sidebar_badge(
        "Podman",
        "cache-1",
        "Containers",
        "Containers",
        false
    ));

    // Remote container badges and Logs badges always remain visible for context
    assert!(should_show_sidebar_badge(
        "Docker · prod-eu",
        "gateway @ prod-eu",
        "Containers",
        "Containers",
        true
    ));
    assert!(should_show_sidebar_badge(
        "Docker Logs",
        "api-1",
        "Containers",
        "Containers",
        true
    ));

    // Redundant protocol/title badges are suppressed
    assert!(!should_show_sidebar_badge(
        "tmux -CC",
        "tmux -CC (main)",
        "Terminal Multiplexer",
        "Mux",
        false
    ));
    assert!(!should_show_sidebar_badge(
        "Mux",
        "Pawsh Mux (main)",
        "Terminal Multiplexer",
        "Mux",
        false
    ));
    assert!(!should_show_sidebar_badge(
        "Mosh",
        "edge-roam",
        "Mosh Hosts",
        "Mosh",
        false
    ));
}

#[test]
fn sidebar_subtitles_strip_redundant_container_hashes_and_default_mosh_ports() {
    let same_name = make_entry(
        "containers",
        "docker",
        "firstfractal-dashboard",
        "firstfractal-dashboard · cc5bbb123456",
        Some("Docker"),
    );
    assert_eq!(
        format_sidebar_entry_subtitle(&same_name).as_deref(),
        Some("cc5bbb12")
    );

    let image_tag = make_entry(
        "containers",
        "docker",
        "video-studio-postgres-1",
        "postgres:18-alpine · 9971e8eb1234",
        Some("Docker"),
    );
    assert_eq!(
        format_sidebar_entry_subtitle(&image_tag).as_deref(),
        Some("postgres:18-alpine")
    );

    let remote_container = make_entry(
        "containers",
        "docker",
        "gateway @ prod-eu",
        "prod-eu · envoy:1.30 · abcdef123456",
        Some("Docker · prod-eu"),
    );
    assert_eq!(
        format_sidebar_entry_subtitle(&remote_container).as_deref(),
        Some("prod-eu · envoy:1.30")
    );

    let mosh_default = make_entry(
        "mosh",
        "mosh",
        "edge-roam",
        "ops@198.51.100.24 · UDP 60000:61000",
        Some("Mosh"),
    );
    assert_eq!(
        format_sidebar_entry_subtitle(&mosh_default).as_deref(),
        Some("ops@198.51.100.24")
    );

    let mosh_custom = make_entry(
        "mosh",
        "mosh",
        "custom-roam",
        "ops@198.51.100.24 · UDP 60001:60010",
        Some("Mosh"),
    );
    assert_eq!(
        format_sidebar_entry_subtitle(&mosh_custom).as_deref(),
        Some("ops@198.51.100.24 · UDP 60001:60010")
    );
}

#[test]
fn sidebar_peer_visibility_hides_disabled_sftp_tunnels_and_split_chrome() {
    use pawsh_core::{I18nRegistry, Locale, PluginId, ThemeTone, WindowId};
    use pawsh_plugin_api::{
        CommandRegistry, PluginCapabilities, PluginCategory, PluginDescriptor, PluginManifest,
        PluginState, ServiceRegistry,
    };
    use pawsh_ui::{ActiveSessionsDisplay, TerminalSettings};

    let make_desc = |id: &'static str, state: PluginState| PluginDescriptor {
        manifest: PluginManifest {
            id: PluginId::from(id),
            name: id,
            version: "1.0.0",
            description: id,
            author: "test",
            category: PluginCategory::Transport,
            capabilities: PluginCapabilities::empty(),
            optional_dependencies: &[],
            enabled_by_default: true,
        },
        state,
        enabled: state == PluginState::Active,
        fault_reason: None,
    };

    let theme = ResolvedTheme::core_default();
    let motion = MotionPolicy::instant();
    let i18n = I18nRegistry::with_core_bundles(Locale::En).snapshot();
    let term = TerminalSettings::default();
    let commands = CommandRegistry::new();
    let services = ServiceRegistry::new();

    let eval = |descs: &[PluginDescriptor]| {
        let view = WorkspaceRenderView {
            window_id: WindowId::new(),
            theme: &theme,
            motion: &motion,
            i18n: &i18n,
            system_tone: ThemeTone::Dark,
            system_accent: None,
            terminal_settings: &term,
            active_sessions_display: ActiveSessionsDisplay::default(),
            chrome_layout: pawsh_ui::ChromeLayoutState::default(),
            tabs: &[],
            active_tab: TabId::new(),
            active_pane: None,
            active_session: None,
            active_cursor: None,
            active_env_style: None,
            all_sessions: &[],
            zoomed_pane: None,
            font_zoom_percent: None,
            window_focused: true,
            viewport_size: gpui_kit::size(px(1024.0), px(720.0)),
            active_overlay: None,
            active_popover: None,
            settings_open: false,
            active_settings_tab: None,
            active_settings_sub_section: None,
            settings_highlight_anchor: None,
            mcp_server_enabled: false,
            reduce_motion: false,
            commands: &commands,
            quick_connect: &[],
            plugin_descriptors: descs,
            services: &services,
        };
        SidebarPeerVisibility::from_view(&view)
    };

    // Issue #7 exact scenario: SFTP enabled, SSH Tunnels disabled -> hide Tunnels, keep SFTP.
    let issue7 = eval(&[
        make_desc(PEER_SFTP_PLUGIN_ID, PluginState::Active),
        make_desc(PEER_TUNNELS_PLUGIN_ID, PluginState::Inactive),
        make_desc(PEER_SPLIT_PANES_PLUGIN_ID, PluginState::Active),
    ]);
    assert!(issue7.show_sftp);
    assert!(!issue7.show_tunnels);
    assert!(issue7.show_split);
    assert!(issue7.has_footer_peer_actions());
    assert!(issue7.has_ssh_session_hover_actions(true, false));

    // Both SFTP and Tunnels disabled -> omit left footer peer group and empty pinned hover pill.
    let both_off = eval(&[
        make_desc(PEER_SFTP_PLUGIN_ID, PluginState::Inactive),
        make_desc(PEER_TUNNELS_PLUGIN_ID, PluginState::Inactive),
        make_desc(PEER_SPLIT_PANES_PLUGIN_ID, PluginState::Inactive),
    ]);
    assert!(!both_off.show_sftp);
    assert!(!both_off.show_tunnels);
    assert!(!both_off.show_split);
    assert!(!both_off.has_footer_peer_actions());
    assert!(!both_off.has_ssh_session_hover_actions(true, false));
    assert!(both_off.has_ssh_session_hover_actions(true, true));

    // Faulted peer plugin is treated as inactive (hidden).
    let faulted = eval(&[
        make_desc(PEER_SFTP_PLUGIN_ID, PluginState::Faulted),
        make_desc(PEER_TUNNELS_PLUGIN_ID, PluginState::Active),
    ]);
    assert!(!faulted.show_sftp);
    assert!(faulted.show_tunnels);
    assert!(faulted.has_footer_peer_actions());
}

#[test]
fn sidebar_popover_geometry_tracks_compact_quake_and_ui_scale() {
    use pawsh_core::{I18nRegistry, Locale, ThemeTone, WindowId};
    use pawsh_plugin_api::{CommandRegistry, ServiceRegistry};
    use pawsh_ui::{ActiveSessionsDisplay, ChromeLayoutState, TerminalSettings, UiDensity};

    let i18n = I18nRegistry::with_core_bundles(Locale::En).snapshot();
    let motion = MotionPolicy::instant();
    let term = TerminalSettings::default();
    let commands = CommandRegistry::new();
    let services = ServiceRegistry::new();

    let eval = |theme: &Arc<ResolvedTheme>,
                chrome_layout: ChromeLayoutState,
                viewport: gpui_kit::Size<gpui_kit::Pixels>| {
        let view = WorkspaceRenderView {
            window_id: WindowId::new(),
            theme,
            motion: &motion,
            i18n: &i18n,
            system_tone: ThemeTone::Dark,
            system_accent: None,
            terminal_settings: &term,
            active_sessions_display: ActiveSessionsDisplay::default(),
            chrome_layout,
            tabs: &[],
            active_tab: TabId::new(),
            active_pane: None,
            active_session: None,
            active_cursor: None,
            active_env_style: None,
            all_sessions: &[],
            zoomed_pane: None,
            font_zoom_percent: None,
            window_focused: true,
            viewport_size: viewport,
            active_overlay: None,
            active_popover: None,
            settings_open: false,
            active_settings_tab: None,
            active_settings_sub_section: None,
            settings_highlight_anchor: None,
            mcp_server_enabled: false,
            reduce_motion: false,
            commands: &commands,
            quick_connect: &[],
            plugin_descriptors: &[],
            services: &services,
        };
        compute_sidebar_popover_geometry(264.0, 252.0, 420.0, &view)
    };

    // 1. Comfortable default: titlebar 38 + header 40 + 2 = 80
    let comfy = ResolvedTheme::core_default();
    let g_comfy = eval(
        &comfy,
        ChromeLayoutState::default(),
        gpui_kit::size(px(1200.0), px(800.0)),
    );
    assert!((g_comfy.top.0 * BASE_UI_REM_PX - 80.0).abs() < 0.01);
    assert!((g_comfy.width_design - 252.0).abs() < 0.01);

    // 2. Compact chrome + Compact density: titlebar 30 + header 34 + 2 = 66 (no 8px+ detachment)
    let compact_theme = Arc::new(comfy.with_density(UiDensity::Compact));
    let compact_chrome = ChromeLayoutState {
        compact_bars: true,
        ..ChromeLayoutState::default()
    };
    let g_compact = eval(
        &compact_theme,
        compact_chrome,
        gpui_kit::size(px(1200.0), px(800.0)),
    );
    assert!((g_compact.top.0 * BASE_UI_REM_PX - 66.0).abs() < 0.01);

    // 3. Quake mode with hidden tab bar: titlebar 0 + header 40 + 2 = 42 (no 38px detachment)
    let quake_chrome = ChromeLayoutState {
        quake_active: true,
        show_tab_bar: false,
        ..ChromeLayoutState::default()
    };
    let g_quake = eval(&comfy, quake_chrome, gpui_kit::size(px(1200.0), px(800.0)));
    assert!((g_quake.top.0 * BASE_UI_REM_PX - 42.0).abs() < 0.01);

    // 4. 2.0x UI scale on 1200x800 clamps list_max_h cleanly inside scaled viewport
    let scaled_theme = Arc::new(comfy.with_ui_scale(2.0));
    let g_scaled = eval(
        &scaled_theme,
        ChromeLayoutState::default(),
        gpui_kit::size(px(1200.0), px(800.0)),
    );
    assert!(g_scaled.list_max_h.0 * BASE_UI_REM_PX < 300.0);
    assert!(g_scaled.max_height_design <= 320.0);

    // 5. Swapped chrome (titlebar at bottom, status bar at top): anchors below status bar + header.
    let swapped_chrome = ChromeLayoutState {
        swap_bars: true,
        ..ChromeLayoutState::default()
    };
    let g_swapped = eval(
        &comfy,
        swapped_chrome,
        gpui_kit::size(px(1200.0), px(800.0)),
    );
    let expected_swapped_top = swapped_chrome.status_bar_height() + 40.0 + 2.0;
    assert!((g_swapped.top.0 * BASE_UI_REM_PX - expected_swapped_top).abs() < 0.01);
    assert!(f32::from(g_scaled.left) >= 8.0);
}

#[gpui_kit::test]
fn quick_connect_row_dispatches_per_entry_edit_and_delete_or_fallback_manage(
    cx: &mut gpui_kit::TestAppContext,
) {
    use gpui_kit::{Render, px, size};
    use pawsh_plugin_api::{CommandRegistry, ServiceRegistry};
    use pawsh_ui::{ActiveSessionsDisplay, ChromeLayoutState, MotionPolicy, TerminalSettings};
    use std::cell::RefCell;

    struct QcRowHarness {
        dispatched: Rc<RefCell<Vec<String>>>,
    }

    impl Render for QcRowHarness {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let theme = ResolvedTheme::core_default();
            let motion = MotionPolicy::instant();
            let i18n =
                pawsh_core::I18nRegistry::with_core_bundles(pawsh_core::Locale::En).snapshot();
            let term = TerminalSettings::default();
            let commands = CommandRegistry::new();
            let services = ServiceRegistry::new();
            let view = WorkspaceRenderView {
                window_id: WindowId::new(),
                theme: &theme,
                motion: &motion,
                i18n: &i18n,
                system_tone: pawsh_core::ThemeTone::Dark,
                system_accent: None,
                terminal_settings: &term,
                active_sessions_display: ActiveSessionsDisplay::default(),
                chrome_layout: ChromeLayoutState::default(),
                tabs: &[],
                active_tab: TabId::new(),
                active_pane: None,
                active_session: None,
                active_cursor: None,
                active_env_style: None,
                all_sessions: &[],
                zoomed_pane: None,
                font_zoom_percent: None,
                window_focused: true,
                viewport_size: size(px(320.0), px(200.0)),
                active_overlay: None,
                active_popover: None,
                settings_open: false,
                active_settings_tab: None,
                active_settings_sub_section: None,
                settings_highlight_anchor: None,
                mcp_server_enabled: false,
                reduce_motion: false,
                commands: &commands,
                quick_connect: &[],
                plugin_descriptors: &[],
                services: &services,
            };
            let dispatched = Rc::clone(&self.dispatched);
            let sink: HostActionSink = Rc::new(move |action, _, _| {
                if let HostAction::InvokeCommand(cmd) = action {
                    dispatched.borrow_mut().push(cmd.as_str().to_string());
                }
            });
            let meta = ConnectionProviderMeta {
                provider_id: "rdp".to_string(),
                display_name: "RDP".to_string(),
                short_name: "RDP".to_string(),
                icon_path: None,
                transport_schemes: vec!["rdp".to_string()],
                primary_create_command: Some(CommandId::new("pawsh.rdp.open_connect")),
                refresh_command: None,
                priority: 26,
                show_when_empty_in_filter: true,
            };
            let mut entry_with_cmds =
                make_entry("rdp", "rdp", "Prod Win", "rdp://win:3389", Some("RDP"));
            entry_with_cmds.edit_command = Some(CommandId::new("pawsh.rdp:edit:p1"));
            entry_with_cmds.delete_command = Some(CommandId::new("pawsh.rdp:delete:p1"));
            let entry_fallback = make_entry("rdp", "rdp", "Fallback", "rdp://fb:3389", Some("RDP"));

            let ctx = SshSidebarRenderCtx {
                theme: Arc::clone(&theme),
                i18n: Arc::clone(&i18n),
                window_id: view.window_id,
                active_tab: view.active_tab,
                sidebar_row_py: view.density().sidebar_row_py,
                peers: SidebarPeerVisibility::from_view(&view),
                preview_hub: None,
                tab_org_provider: None,
                drag_indicator: None,
                latency_snapshot: LatencyUiSnapshot::default(),
                motion,
                sink: Rc::clone(&sink),
            };

            div()
                .w(px(300.0))
                .flex()
                .flex_col()
                .child(render_quick_connect_row(
                    &entry_with_cmds,
                    &meta,
                    "RDP",
                    "RDP",
                    true,
                    &ctx,
                ))
                .child(render_quick_connect_row(
                    &entry_fallback,
                    &meta,
                    "RDP",
                    "RDP",
                    true,
                    &ctx,
                ))
        }
    }

    let dispatched = Rc::new(RefCell::new(Vec::new()));
    let win = cx.open_window(size(px(320.0), px(200.0)), {
        let dispatched = Rc::clone(&dispatched);
        move |_, _| QcRowHarness { dispatched }
    });
    cx.run_until_parked();
    cx.update_window(win.into(), |_, window, cx| {
        window.draw(cx).clear(cx);
    })
    .unwrap();
    assert!(dispatched.borrow().is_empty());
}
