# Pawsh Universal Plugin API (2.0)

Pawsh exposes an idiomatic Rust + GPUI Kit 1.1 (GPUI 0.3) built-in plugin architecture split cleanly across two crates:

- **`pawsh-plugin-api`** (Layer 1, **zero UI / GPUI dependencies**, `Send + Sync`): Domain plugin contract (`PawshPlugin`), manifests, capability bitflags, fault-isolated `PluginHost`, lock-free `ActiveHookMask`, `CommandRegistry`, `ServiceRegistry`, `TransportProvider`, `QuickConnectProvider`, `HostEvent`, and `HostAction`.
- **`pawsh-ui`** (Layer 2, GPUI 0.3): Visual & interactive plugin contract (`UiPlugin`), active-only indexed `UiExtensionRegistry` (including configurable Left/Right `PanelDockRegistry` side-panel docking), read-only `WorkspaceRenderView`, deferred `HostActionSink`, and shared accessible native widgets/icons.

Splitting domain logic (`PawshPlugin`) from GPUI rendering (`UiPlugin`) guarantees that domain plugins remain headless-testable without a display server and that background I/O threads never touch GPUI state.

> **Building a third-party external plugin (WASM or Lua)?**
> External plugins run outside Rust compilation inside Pawsh's pure-Rust **`wasmi` 2.0** WebAssembly runtime or hardened Lua VM under explicit user-approved capabilities and stable **ABI v2** (`pawsh-plugin-sdk` + WIT). See the [External Plugin Developer Guide (`docs/plugin-dev-guide.md`)](plugin-dev-guide.md) ([简体中文](plugin-dev-guide_CN.md)).

---

## 1. Core Guarantees

1. **Zero Overhead When Disabled:** Deactivating a plugin purges 100% of its transports, quick-connect providers, services (`ServiceRegistry::unregister_owner`), output observers, sync contributors, commands, GPUI keybindings, hook bitmask bits (`ActiveHookMask`), and active `UiExtensionRegistry` slot indices. Disabled plugins execute **zero** code per frame, per keypress, or per PTY chunk.
2. **Zero Hot-Path Plugin Calls:** Plugins NEVER run per terminal cell, per character, or per PTY output byte. `TerminalPaneView` and `TerminalCanvas` read immutable `Arc<ResolvedTheme>`, `MotionPolicy`, and `Arc<TerminalSnapshot>` directly. Terminal output observers (`TerminalOutputObserver`) run off the UI thread and declare a lock-free dynamic `ObserverInterest` bitmask (`EMPTY`, `LINE`, `RAW_OUTPUT`, `RAW_INPUT`).
3. **Capability Enforcement & Fault Isolation:** Every plugin declares `PluginCapabilities` in its `PluginManifest`. `PluginHost` rejects undeclared registrations and wraps `init`, `activate`, `deactivate`, `on_host_event`, `before_command_execute`, and `shutdown` inside `std::panic::catch_unwind`. A panicking plugin transitions to `PluginState::Faulted` (displayed in **Preferences → Plugins**) without crashing Core or sibling plugins.
4. **Deferred Action Bus (`HostActionSink`):** UI plugins never hold mutable references to `PawshWorkbench`. Interactions emit `HostAction` values through `HostActionSink` (or the zero-overhead `PluginActions` factory), which the workbench drains sequentially—eliminating GPUI mutable borrow re-entrancy panics.

---

## 2. Lifecycle & Configuration

Every built-in plugin pairs a `Box<dyn PawshPlugin>` with a `Box<dyn UiPlugin>` sharing `Arc<RwLock<State>>` (or atomics):

| Phase | Domain (`PawshPlugin`) | UI (`UiPlugin`) | Notes |
| :--- | :--- | :--- | :--- |
| Register | `init(&mut self, ctx: &mut PluginInitContext)` | `UiExtensionRegistry::register` | Register Fluent translations, CLI flags (`register_cli_flag`), and embedded SVGs (`register_svg`). **No disk or network I/O.** |
| Enable | `activate(&mut self, ctx: &mut PluginActivateContext)` | `on_activate(config, config_root, window, cx)` | Load persisted settings, register transports/services/observers/commands/quick-connect/hooks, lazy-load external files (e.g. `~/.ssh/config`, `themes/*.toml`). |
| Live Config | `on_config_changed(&mut self, config: &toml::Value)` | via `HostAction::SavePluginConfig` | Persisted automatically under `[plugins.settings."<plugin_id>"]` in `config.toml`. |
| Disable | `deactivate(&mut self, ctx: &mut PluginDeactivateContext)` | `on_deactivate(window, cx) -> Vec<HostAction>` | Release caches, close background tasks/tunnels, optionally return cleanup actions (e.g. `HostAction::PromoteSplitsToTabs`). Host purges all registrations & services automatically. |
| Exit | `shutdown(&mut self)` | — | Final teardown before app exit. |

Configuration in `config.toml` is strictly namespaced per plugin ID (with JSON Schema autocomplete for all 36 built-in plugin namespaces in `assets/schema/config.schema.json`):

```toml
config_version = 2

[plugins.enabled]
"pawsh.ssh" = true
"pawsh.split_panes" = true
"pawsh.themes" = true
"pawsh.ai" = false

[plugins.settings."pawsh.themes"]
active_theme = "pawsh-obsidian"

[plugins.settings."pawsh.window_effects"]
backdrop_mode = "acrylic"
window_opacity = 0.86

[ui.plugin_panel_docks]
"pawsh.history" = "right"
"pawsh.runbooks" = "right"
```

---

## 3. Capabilities & Extension Points

Declare only the `PluginCapabilities` your plugin uses (`crates/pawsh-plugin-api/src/manifest.rs`):

| Capability Flag | Extension Point | Trait / Hook |
| :--- | :--- | :--- |
| `TRANSPORT` | Custom session transport scheme (`"ssh"`, `"rdp"`, `"vnc"`, `"docker"`, `"serial"`, etc.) | `ctx.register_transport(Arc<dyn TransportProvider>)` |
| `QUICK_CONNECT` | Searchable session entries + direct target parser | `ctx.register_quick_connect(Arc<dyn QuickConnectProvider>)` |
| `COMMANDS` / `KEYBINDINGS` | Named commands & platform-aware GPUI keybindings | `ctx.register_command(CommandSpec)` + `UiPlugin::handle_command` |
| `TITLEBAR_UI` | Left/Right titlebar controls, configurable visibility & per-tab badges | `UiPlugin::render_titlebar_slot`, `titlebar_buttons`, `render_tab_badge` |
| `SIDEBAR_UI` | Collapsible workspace sidebar or drawer (dockable **Left** or **Right**) | `UiPlugin::render_sidebar`, `dockable_side_panel` |
| `WORKSPACE_LAYOUT` | Multi-pane layout strategy (e.g. split panes) | `UiPlugin::render_workspace_layout` |
| `WORKSPACE_VIEW` | Standalone plugin tab or detached plugin window (e.g. SFTP, Tunnels) | `UiPlugin::render_workspace_view` + `HostAction::OpenPluginTab` / `OpenPluginWindow` |
| `TERMINAL_BAR_UI` | Top/Bottom terminal accessory bar (`TerminalBarDock::Top` / `Bottom`) | `UiPlugin::render_terminal_bar` |
| `PANE_OVERLAY_UI` | Per-pane overlays (`PaneOverlayContext`: command blocks, IntelliSense, drop overlay) | `UiPlugin::render_pane_overlay` |
| `STATUS_BAR_UI` | Bottom bar shell or Left/Right status segments | `UiPlugin::render_bottom_bar`, `render_status_segments` |
| `OVERLAY_UI` | Floating Z4 popovers & Z4/Z5 modal dialogs | `UiPlugin::render_overlay` (matched by `OverlayId`) |
| `SETTINGS_UI` | Dynamic tabs & global search items inside Core's Preferences modal | `UiPlugin::settings_tabs`, `settings_search_items`, `render_settings_tab` |
| `THEME_PROVIDER` | Custom `ThemePalette` provider | `UiPlugin::provide_theme_palette` |
| `SURFACE_EFFECTS` | `SurfaceStyle` + OS window backdrop decorator | `UiPlugin::decorate_surface`, `apply_window_surface` |
| `MOTION_EFFECTS` | `MotionPolicy` easing curves & cursor breathing curve | `UiPlugin::provide_motion_policy` |
| `ROW_HIGHLIGHTER` | Lock-free terminal row syntax/trigger highlighting | `pawsh_core::RowHighlighter` / `InlineRowHighlighterService` |
| `ENV_ISOLATION` | Session environment badges, auto-theme/tint & command guard | `before_command_execute` / `EnvironmentStylePolicy` |
| `FILE_DROP` | External drag-and-drop file handlers onto terminal panes | `HostEvent::ExternalFilesHover` / `ExternalFilesDropped` |
| `SESSION_HOOKS` | Low-frequency lifecycle events (`HostEvent`, gated by `HookFlags`) | `ctx.subscribe_hooks(HookFlags)` + `on_host_event` |
| `SERVICES` | Publishing or consuming decoupled runtime services | `ctx.register_service::<T>(Arc<T>)` / `ServiceRegistry::get::<T>()` |
| `CLI_FLAGS` | Startup CLI switches (`--my-flag`) | `init_ctx.register_cli_flag(...)` + `HostEvent::CliFlag` |
| `CONFIG_STORAGE` | Namespaced TOML settings persistence | `HostAction::SavePluginConfig` |
| `NETWORK_IO` / `FILESYSTEM_READ` | Explicit capability declaration for network/filesystem access | Enforced in manifests & Plugins Manager capability badges |

---

## 4. Decoupled Runtime Services (`ServiceRegistry`)

Layer-3 plugins NEVER depend on sibling plugin crates in `Cargo.toml`. Instead, Core and active plugins exchange typed `Arc<T>` capabilities via `ServiceRegistry` (`crates/pawsh-plugin-api/src/services.rs`). All plugin-owned services are automatically removed on `deactivate()` (`ServiceRegistry::unregister_owner`).

### Services Added & Hardened in Pawsh 2.0 (Phases 1–6)

| Service Type | Registered By | Primary Consumers | Purpose |
| :--- | :--- | :--- | :--- |
| **`SshJumpTunnelProvider`** | `pawsh.ssh` | `pawsh.rdp`, `pawsh.vnc`, `pawsh.ssh_tunnels` | Enumerates saved/imported SSH hosts (`SshJumpHostSummary`) and opens loopback-only (`127.0.0.1:<ephemeral>`) `-L` forwards (`EphemeralTunnelRequest`) reusing live SSH sessions or dialing `ProxyJump` chains. Returns an RAII **`EphemeralTunnelHandle`** that deterministically tears down listeners and dedicated tunnel sessions on `Drop`, cancel, or SSH plugin disable. |
| **`LaunchConfigService`** | Core (`pawsh.core`) | `pawsh.quick_launch`, `pawsh.tabs`, `pawsh.command_palette` | Enumerates user `launch_configs.toml` and active repository `.pawsh/workspace.toml` launch configurations (`LaunchConfigSummary`, `LaunchConfigSource`), tracks revision changes, and produces collision-free launch `CommandId`s (`encode_launch_config_command_id`). |
| **`RunbooksSyncProvider`** | `pawsh.runbooks` | `pawsh.cloud_sync` | Exports (`export_runbooks_json`) and merges (`merge_runbooks_json`) Markdown runbooks for end-to-end encrypted Cloud Sync with zero crate coupling between Runbooks and Cloud Sync. |
| **`PanelDockRegistry`** | Core (`pawsh.core`) | `pawsh-ui`, `pawsh-app`, all side-panel plugins | Lock-free (`ArcSwap`) registry of per-plugin **`SidePanelDock`** (`Left` / `Right`) overrides synced with `ui.plugin_panel_docks` in `config.toml`. Powers `WorkspaceRenderView::effective_panel_dock`, `UiExtensionRegistry::render_docked_side_panels`, header dock toggle controls, and **Preferences → Workspace & Window → Panel Positions**. |
| **`InlineRowHighlighterService`** | `pawsh.triggers` | Core (`TerminalCanvas`) | Secondary `Arc<dyn pawsh_core::RowHighlighter>` composed alongside `pawsh.highlighter` to highlight trigger matches inline with WCAG AAA legibility across all 4 High-Contrast themes and instant cleanup on hot-disable. |
| **`LocalVaultKeyProvider`** | `pawsh.cloud_sync` | `pawsh.ai` (and future plugins) | Exposes `is_vault_unlocked()`, monotonic `vault_unlock_epoch()`, and domain-separated HKDF-SHA256 key derivation (`derive_local_key`) returning `Zeroizing<[u8; 32]>` so optional plugins can encrypt local data at rest using the user's Cloud Sync Vault without coupling to `pawsh-plugin-cloud-sync`. |
| **`HistoryService`** *(Layer 0 `pawsh_core::history`)* | Core (`pawsh.core`) | Core (`Ctrl+R`, ghost text), `pawsh.history`, `pawsh.intellisense`, `pawsh.cloud_sync` | Non-blocking pure-Rust `redb` command history engine running disk I/O strictly on a background Tokio blocking task with lock-free/short-lock in-memory snapshots, P1.5 `SecretRedactor` scrubbing, idempotent shell history import, and encrypted sync export/merge. |
| **`EnvironmentStylePolicy`** | `pawsh.env_isolation` | `pawsh.triggers` | Evaluates trigger-requested `OverrideEnvPreset` styles through active environment-isolation master switches, custom colors, and per-host opt-outs. |
| **`ThemeCatalogProvider`** | `pawsh.themes` | Core, `pawsh.ssh`, `pawsh.env_isolation` | Enumerates all 14 built-in + custom `themes/*.toml` entries (`ThemeCatalogEntry`) and resolves theme IDs into `ThemePalette` for per-pane appearance overrides and auto-theming. |
| **`ProfileAppearanceProvider`** | `pawsh.ssh` (transports) | Core (`PawshWorkbench`) | Queries live persisted `AppearanceOverrides` (`ProfileAppearanceLookup`) for open remote sessions so editing or resetting a host's appearance updates already-open panes immediately. |

### Core & Foundational Services

| Service Type | Registered By | Purpose |
| :--- | :--- | :--- |
| **`RemoteCommandRunner`** | `pawsh.ssh` | One-shot non-interactive exec channels (`exec`) and independent multiplexed exec transports (`create_exec_transport`) consumed by `pawsh.telemetry`, `pawsh.intellisense`, `pawsh.containers`, `pawsh.sftp`, and `pawsh.history`. |
| **`WorkspaceHub`** | Core | Multi-window pane enumeration (`BroadcastTargetInfo`), lock-free FIFO multi-pane input broadcast (`send_bytes`), and cross-window tab drag-and-drop hit slots (`TabSlotRect`). |
| **`AsyncRuntimeService`** | Core | Shared handle to Pawsh's dedicated `"pawsh-io"` Tokio runtime so async plugins never spawn redundant thread pools. |
| **`TerminalOutputObserverRegistry`** | Core | Lock-free (`ArcSwap`) off-UI fan-out of completed lines and raw I/O chunks gated by dynamic `ObserverInterest` bitmasks (`EMPTY` incurs ~1 ns zero-allocation fast path). |
| **`SyncContributorRegistry`** | Core | Deterministic registry of plugin `SyncContributor` scopes participating in encrypted Cloud Sync push/pull cycles. |
| **`TabOrganizationProvider`** | `pawsh.tabs` | Tab pins, collapsible colored groups, unread indicators, watermarks, context menus, and cross-window drag payloads. |
| **`TerminalSessionInspector`** & **`SearchOverlayStore`** | Core | Cooperative-cancel soft-wrapped scrollback search, strided minimap sampling, scroll metrics, and selected text queries. |
| **`SnippetProvider`**, **`SessionExporter`**, **`VisualEffectsProvider`**, **`CommandExecutionInterceptor`**, **`SettingsSnapshotProvider`**, **`KeybindingsSnapshotProvider`** | Respective owners | Decoupled contracts for variable-expanded snippet launches, `.txt`/`.ans`/`.html` transcript export, wallpaper/shader descriptors, pre-execution command guards, config table snapshots, and keybinding conflict inspection. |

---

## 5. Side-Panel Docking Contract (`SidePanelDock`)

Any plugin providing a collapsible sidebar or drawer (`PluginCapabilities::SIDEBAR_UI`) automatically supports user-configurable **Left / Right** docking:

1. Declare its default edge via `UiPlugin::dockable_side_panel(&self) -> Option<DockableSidePanelDescriptor>` specifying `default_dock: SidePanelDock::Left | SidePanelDock::Right` and whether the panel renders its own dock-edge toggle button (`provides_own_dock_control`).
2. Read the live resolved edge inside `render_sidebar` via `view.effective_panel_dock(PLUGIN_ID, SidePanelDock::Right)` (backed by `PanelDockRegistry`).
3. Emit `HostAction::TogglePluginPanelDock(PluginId::from(PLUGIN_ID))` or `HostAction::SetPluginPanelDock { plugin_id, dock }` from a header button; Core persists the update to `ui.plugin_panel_docks` in `config.toml` off the UI thread and refreshes every open window immediately.

---

## 6. Events (`HostEvent`), Hooks (`HookFlags`) & Deferred Actions (`HostAction`)

- **`HostEvent`** (broadcast ONLY to active plugins whose `HookFlags` match; raw PTY byte streams are never sent on `HostEvent`):
  - Session lifecycle: `SessionOpened`, `SessionClosed`, `SessionStateChanged`, `SessionTitleChanged`, `SessionResized`, `SessionBell`, `SessionTransportEvent`, `SessionBackgroundActivity`, `SessionRunningCommandChanged`, `SessionCwdUpdated` (`OSC 7`), `CwdChanged`, `CommandBlockUpdated` (`OSC 133`), `CommandFinished`, `TerminalProgressChanged` (`OSC 9;4`), `TerminalNotification` (`OSC 9/99/777`), `TerminalLineOutput` (bounded 4 KiB).
  - Workspace & files: `ActiveTabChanged`, `ActivePaneChanged`, `TabOpened`, `TabClosed`, `ExternalFilesHover`, `ExternalFilesDropped`, `TerminalInputActivity`.
  - System, config & plugins: `PluginEnabled`, `PluginDisabled`, `AppearanceChanged`, `TerminalConfigChanged`, `LocaleChanged`, `SystemAppearanceChanged`, `SystemAccentChanged`, `SystemHighContrastChanged`, `SystemWake`, `NetworkChanged`, `ConfigSaved`, `ConfigReloadedExternally`, `ThemesChangedExternally`, `CliFlag`.
- **Key `HostAction` Variants** (emitted via `HostActionSink` or `PluginActions`):
  - **Tabs & Sessions:** `OpenTab`, `OpenLocalTab`, `CloseTab`, `CloseTabs`, `SelectTab`, `ReorderTabs`, `DuplicateTab`, `SetTabTitle`, `SetTabColor`, `ReconnectSession`, `ReconnectActiveSession`, `SendTransportControl`, `UpdateDesktopLiveSettings`.
  - **Safe Command Insertion & Guarded Execution:**
    - `InsertTerminalCommand { session_id, command }` — safely places text into the active prompt **without executing** (respecting bracketed paste & multi-line paste confirmation).
    - **`ExecuteGuardedCommand { session_id, command }`** — used by Runbooks (`pawsh.runbooks`) and History (`pawsh.history`); Core **always** routes the command through `ON_COMMAND_INTERCEPT` (`pawsh.env_isolation` PROD/STAGING guard) and refuses alternate-screen injection before writing a single byte to the PTY/SSH transport.
    - `RerunCommandBlock`, `ToggleCommandBlock`, `CopyCommandBlock`, `SendSessionInput`, `SendBroadcastInput`.
  - **Layout & Side-Panel Docking:** `SplitPane`, `SplitActive`, `ClosePane`, `FocusPane`, `FocusSession`, `TogglePaneZoom`, `SetSplitRatio`, `PromoteSplitsToTabs`, **`SetPluginPanelDock`**, **`TogglePluginPanelDock`**.
  - **UI, Overlays, Multi-Window & Settings:** `OpenOverlay`, `CloseOverlay`, `ToggleOverlay`, `OpenPopover`, `ClosePopover`, `TogglePopover`, `ToggleSettings`, `OpenSettingsTab`, `CloseSettings`, `OpenNewWindow`, `OpenNewWindowWithTarget`, `OpenPluginTab`, `OpenPluginWindow`, `ClosePluginTab`, `ShowNotice`.
  - **Plugin, Sync & Appearance:** `SetPluginEnabled`, `SavePluginConfig`, `ApplySyncedConfig`, `SetLocale`, `NotifyAppearanceChanged`, `RefreshWindowSurface`, `RefreshHighlighter`, `RefreshEnvironment`, `RefreshSessionVisuals`, `RefreshSearchOverlay`, `ScrollSessionToAbsLine`, `NotifyPluginUi`.
  - **Private Routing:** `HostAction::plugin_message(PLUGIN_ID, MyMsg::Foo)` (or `ACTIONS.message(MyMsg::Foo)`) → routed directly to your `UiPlugin::handle_message`.

---

## 7. Minimal Built-in Plugin Example

```rust
use gpui_kit::{AnyElement, App, IntoElement, ParentElement, Styled, Window, div, px};
use pawsh_core::PluginId;
use pawsh_plugin_api::{
    CommandId, CommandSpec, HostAction, KeybindingSpec, PawshPlugin, PluginActivateContext,
    PluginCapabilities, PluginCategory, PluginManifest, PluginResult, StatusAlign,
};
use pawsh_ui::{HostActionSink, UiPlugin, WorkspaceRenderView};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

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

Register built-in plugins behind their own Cargo feature flag in `crates/pawsh-app/src/bootstrap.rs`. For standalone third-party plugins distributed as `.wasm` or `.lua` packages (without recompiling Pawsh), use **External Plugin ABI v2** documented in [`docs/plugin-dev-guide.md`](plugin-dev-guide.md).
