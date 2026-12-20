# Pawsh Universal Plugin API

Pawsh exposes an idiomatic Rust + GPUI 0.3 plugin architecture split cleanly across two crates:

- **`pawsh-plugin-api`** (Layer 1, **zero UI / GPUI dependencies**, `Send + Sync`): Domain plugin contract (`PawshPlugin`), manifests, capability bitflags, fault-isolated `PluginHost`, lock-free `ActiveHookMask`, `CommandRegistry`, `TransportProvider`, `QuickConnectProvider`, `HostEvent`, and `HostAction`.
- **`pawsh-ui`** (Layer 2, GPUI 0.3): Visual & interactive plugin contract (`UiPlugin`), active-only indexed `UiExtensionRegistry`, read-only `WorkspaceRenderView`, deferred `HostActionSink`, and shared quiet native widgets/icons.

Splitting domain logic (`PawshPlugin`) from GPUI rendering (`UiPlugin`) guarantees that domain plugins remain headless-testable without a display server and that background I/O threads never touch GPUI state.

---

## 1. Core Guarantees

1. **Zero Overhead When Disabled:** Deactivating a plugin purges 100% of its transports, quick-connect providers, commands, GPUI keybindings, hook bitmask bits (`ActiveHookMask`), and active `UiExtensionRegistry` slot indices. Disabled plugins execute **zero** code per frame, per keypress, or per PTY chunk.
2. **Zero Hot-Path Plugin Calls:** Plugins NEVER run per terminal cell, per character, or per PTY output byte. `TerminalPaneView` and `TerminalCanvas` read immutable `Arc<ResolvedTheme>`, `MotionPolicy`, and `Arc<TerminalSnapshot>` directly.
3. **Capability Enforcement & Fault Isolation:** Every plugin declares `PluginCapabilities` in its `PluginManifest`. `PluginHost` rejects undeclared registrations and wraps `init`, `activate`, `deactivate`, `on_host_event`, and `shutdown` inside `std::panic::catch_unwind`. A panicking plugin transitions to `PluginState::Faulted` (displayed in `Preferences -> Plugins`) without crashing Core or sibling plugins.
4. **Deferred Action Bus (`HostActionSink`):** UI plugins never hold mutable references to `PawshWorkbench`. Interactions emit `HostAction` values through `HostActionSink`, which the workbench drains sequentially—eliminating GPUI mutable borrow re-entrancy panics.

---

## 2. Lifecycle & Configuration

Every plugin pairs a `Box<dyn PawshPlugin>` with a `Box<dyn UiPlugin>` sharing `Arc<RwLock<State>>` (or atomics):

| Phase | Domain (`PawshPlugin`) | UI (`UiPlugin`) | Notes |
| :--- | :--- | :--- | :--- |
| Register | `init(&mut self, ctx: &mut PluginInitContext)` | `UiExtensionRegistry::register` | Declare CLI flags (`register_cli_flag`) and embedded SVGs (`register_svg`). **No disk or network I/O.** |
| Enable | `activate(&mut self, ctx: &mut PluginActivateContext)` | `on_activate(config, config_root, window, cx)` | Load persisted settings, register transports/commands/quick-connect/hooks, lazy-load external files (e.g. `~/.ssh/config`, `themes/*.toml`). |
| Live Config | `on_config_changed(&mut self, config: &toml::Value)` | via `HostAction::SavePluginConfig` | Persisted automatically under `[plugins.settings."<plugin_id>"]` in `config.toml`. |
| Disable | `deactivate(&mut self, ctx: &mut PluginDeactivateContext)` | `on_deactivate(window, cx) -> Vec<HostAction>` | Release caches, close plugin state, optionally return cleanup actions (e.g. `HostAction::PromoteSplitsToTabs`). Host purges all registrations automatically. |
| Exit | `shutdown(&mut self)` | — | Final teardown before app exit. |

Configuration in `config.toml` is strictly namespaced per plugin ID:

```toml
[plugins.enabled]
"pawsh.ssh" = true
"pawsh.split_panes" = true
"pawsh.themes" = true

[plugins.settings."pawsh.themes"]
active_theme = "pawsh-obsidian"

[plugins.settings."pawsh.window_effects"]
backdrop_mode = "acrylic"
window_opacity = 0.86
```

---

## 3. Capabilities & 12 Universal Extension Points

Declare only the `PluginCapabilities` your plugin uses:

| Capability Flag | Extension Point | Trait / Hook |
| :--- | :--- | :--- |
| `TRANSPORT` | Custom session transport scheme (e.g. `"ssh"`, `"docker"`, `"serial"`) | `ctx.register_transport(Arc<dyn TransportProvider>)` |
| `QUICK_CONNECT` | Searchable session entries + direct target parser | `ctx.register_quick_connect(Arc<dyn QuickConnectProvider>)` |
| `COMMANDS` / `KEYBINDINGS` | Named commands & platform-aware GPUI keybindings | `ctx.register_command(CommandSpec)` + `UiPlugin::handle_command` |
| `TITLEBAR_UI` | Left/Right titlebar controls + per-tab badges | `UiPlugin::render_titlebar_slot`, `render_tab_badge` |
| `SIDEBAR_UI` | Collapsible workspace sidebar panel | `UiPlugin::render_sidebar` |
| `WORKSPACE_LAYOUT` | Multi-pane layout strategy (e.g. split panes) | `UiPlugin::render_workspace_layout` |
| `STATUS_BAR_UI` | Bottom bar shell (`provides_bottom_bar_shell`) or Left/Right status segments | `UiPlugin::render_bottom_bar`, `render_status_segments` |
| `OVERLAY_UI` | Floating Z4 popovers & Z4/Z5 modal dialogs | `UiPlugin::render_overlay` (matched by `OverlayId`) |
| `SETTINGS_UI` | Dynamic tabs inside Core's `420px` Preferences drawer | `UiPlugin::settings_tabs`, `render_settings_tab` |
| `THEME_PROVIDER` | Custom `ThemePalette` provider | `UiPlugin::provide_theme_palette` |
| `SURFACE_EFFECTS` | `SurfaceStyle` + OS window backdrop decorator | `UiPlugin::decorate_surface`, `apply_window_surface` |
| `MOTION_EFFECTS` | `MotionPolicy` easing curves & cursor breathing curve | `UiPlugin::provide_motion_policy` |
| `SESSION_HOOKS` | Low-frequency lifecycle events (`HostEvent`, gated by `HookFlags`) | `ctx.subscribe_hooks(HookFlags)` + `on_host_event` |
| `CLI_FLAGS` | Startup CLI switches (`--my-flag`) | `init_ctx.register_cli_flag(...)` + `HostEvent::CliFlag` |
| `CONFIG_STORAGE` | Namespaced TOML settings persistence | `HostAction::SavePluginConfig` |

---

## 4. Events (`HostEvent`) & Deferred Actions (`HostAction`)

- **`HostEvent`** (broadcast ONLY to active plugins whose `HookFlags` match):
  `SessionOpened`, `SessionClosed`, `SessionStateChanged`, `SessionTitleChanged`, `SessionResized`, `SessionBell`, `SessionTransportEvent`, `ActiveTabChanged`, `ActivePaneChanged`, `PluginEnabled`, `PluginDisabled`, `AppearanceChanged`, `TerminalConfigChanged`, `CliFlag`.
- **`HostAction`** (emitted via `HostActionSink` or returned from plugin UI hooks):
  - Tabs & Sessions: `OpenTab(SessionTarget)`, `OpenLocalTab`, `CloseTab`, `SelectTab`, `ReconnectSession`, `SendTransportControl`
  - Layout: `SplitPane`, `SplitActive`, `ClosePane`, `FocusPane`, `FocusSession`, `TogglePaneZoom`, `SetSplitRatio`, `PromoteSplitsToTabs`
  - UI & Settings: `OpenOverlay`, `CloseOverlay`, `ToggleOverlay`, `OpenPopover`, `ClosePopover`, `TogglePopover`, `ToggleSettings`, `OpenSettingsTab`, `CloseSettings`
  - Plugin & Appearance: `SetPluginEnabled`, `SavePluginConfig`, `NotifyAppearanceChanged`, `RefreshWindowSurface`, `NotifyPluginUi`
  - Private Routing: `HostAction::plugin_message(PLUGIN_ID, MyMsg::Foo)` -> routed directly to your `UiPlugin::handle_message`!

---

## 5. Minimal Custom Plugin Example

```rust
use gpui::{AnyElement, App, IntoElement, ParentElement, Styled, Window, div, px};
use pawsh_core::PluginId;
use pawsh_plugin_api::{
    CommandId, CommandSpec, HostAction, KeybindingSpec, PawshPlugin, PluginActivateContext,
    PluginCapabilities, PluginCategory, PluginManifest, PluginResult, StatusAlign,
};
use pawsh_ui::{HostActionSink, UiPlugin, WorkspaceRenderView};
use std::sync::{Arc, atomic::{AtomicUsize, Ordering}};

pub const PLUGIN_ID: &str = "community.counter";

pub fn create_plugin() -> (Box<dyn PawshPlugin>, Box<dyn UiPlugin>) {
    let count = Arc::new(AtomicUsize::new(0));
    (
        Box::new(CounterPlugin),
        Box::new(CounterUiPlugin { count }),
    )
}

struct CounterPlugin;

impl PawshPlugin for CounterPlugin {
    fn manifest(&self) -> PluginManifest {
        PluginManifest {
            id: PluginId::new(PLUGIN_ID),
            name: "Click Counter",
            version: "0.1.0",
            description: "Adds a live counter pill to the status bar.",
            author: "Community",
            category: PluginCategory::Utility,
            capabilities: PluginCapabilities::COMMANDS
                | PluginCapabilities::KEYBINDINGS
                | PluginCapabilities::STATUS_BAR_UI,
            enabled_by_default: true,
            optional_dependencies: &["pawsh.status_bar"],
        }
    }

    fn activate(&mut self, ctx: &mut PluginActivateContext<'_>) -> PluginResult<()> {
        ctx.register_command(
            CommandSpec::new("counter.increment", PLUGIN_ID, "Increment Counter")
                .with_keybinding(KeybindingSpec::new("cmd-alt-i", "ctrl-alt-i")),
        )?;
        Ok(())
    }
}

struct CounterUiPlugin {
    count: Arc<AtomicUsize>,
}

impl UiPlugin for CounterUiPlugin {
    fn id(&self) -> PluginId {
        PluginId::new(PLUGIN_ID)
    }

    fn capabilities(&self) -> PluginCapabilities {
        PluginCapabilities::COMMANDS
            | PluginCapabilities::KEYBINDINGS
            | PluginCapabilities::STATUS_BAR_UI
    }

    fn handle_command(
        &mut self,
        cmd: &CommandId,
        _view: &WorkspaceRenderView<'_>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        if cmd.as_str() == "counter.increment" {
            self.count.fetch_add(1, Ordering::Relaxed);
            return vec![HostAction::NotifyPluginUi];
        }
        Vec::new()
    }

    fn render_status_segments(
        &self,
        align: StatusAlign,
        view: &WorkspaceRenderView<'_>,
        _sink: &HostActionSink,
    ) -> Vec<AnyElement> {
        if align != StatusAlign::Right {
            return Vec::new();
        }
        let n = self.count.load(Ordering::Relaxed);
        vec![
            div()
                .px(px(6.0))
                .text_size(px(11.0))
                .text_color(view.theme.text_muted)
                .child(format!("Count: {n}"))
                .into_any_element(),
        ]
    }
}
```

Register your plugin pair in `crates/pawsh-app/src/bootstrap.rs` (or a custom embedding binary using `pawsh_app`), and it immediately appears in `Preferences -> Plugins`, Command Palette, keybindings, and status bar with full live toggle support.
