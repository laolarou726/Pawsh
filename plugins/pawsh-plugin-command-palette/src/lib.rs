//! Toggleable universal Command Palette & Quick Connect omni-search modal plugin for Pawsh.
//!
//! Fuzzy searches both all active commands in [`CommandRegistry`] and all active
//! [`QuickConnectProvider`]s (including direct connection string parsing when a transport
//! plugin like `pawsh.ssh` is enabled), while continuing to work seamlessly with zero
//! transport plugins enabled.

pub mod i18n;
pub mod modal;
pub mod search;

use gpui_kit::{AnyElement, App, Keystroke, Window};
use parking_lot::RwLock;
use pawsh_core::{I18nSnapshot, Locale, PluginId, SessionTarget, SplitDirection};
use pawsh_plugin_api::{
    CommandId, CommandRegistry, CommandSpec, HookFlags, HostAction, HostEvent, KeybindingSpec,
    OverlayId, PawshPlugin, PluginActivateContext, PluginCapabilities, PluginCategory,
    PluginInitContext, PluginManifest, PluginResult, QuickConnectProvider, SnippetProvider,
    TitlebarButtonDescriptor, TitlebarSlot,
};
use pawsh_ui::components::{TextEditOutcome, TextEditState, VirtualScrollHandle};
use pawsh_ui::{HostActionSink, IconName, UiPlugin, WorkspaceRenderView};
use search::{
    CMD_SNIPPET_LAUNCH_PREFIX, PaletteItem, build_palette_items_with_snippets,
    resolve_snippet_provider, snippet_launch_command_id,
};
use serde::{Deserialize, Serialize};
use std::any::Any;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

pub const PLUGIN_ID: &str = "pawsh.command_palette";
pub const OVERLAY_ID: &str = "pawsh.command_palette";
pub const CMD_TOGGLE_PALETTE: &str = "palette.toggle";
pub const CMD_CLEAR_PINNED: &str = "palette.clear_pinned";
pub const TITLEBAR_BTN_SEARCH: &str = "pawsh.command_palette.search";
pub const CLI_FLAG_OPEN_QUICK_CONNECT: &str = "--open-quick-connect";
pub const MAX_PINNED_COMMANDS: usize = 16;

const CAPABILITIES: PluginCapabilities = PluginCapabilities::COMMANDS
    .union(PluginCapabilities::KEYBINDINGS)
    .union(PluginCapabilities::TITLEBAR_UI)
    .union(PluginCapabilities::OVERLAY_UI)
    .union(PluginCapabilities::CONFIG_STORAGE)
    .union(PluginCapabilities::CLI_FLAGS);

/// Returns `true` if `cmd_id` can be pinned to the top titlebar.
#[inline]
#[must_use]
pub fn is_command_pinnable(cmd_id: &str) -> bool {
    let trimmed = cmd_id.trim();
    !trimmed.is_empty() && trimmed != CMD_TOGGLE_PALETTE && trimmed != CMD_CLEAR_PINNED
}

/// Persisted configuration under `[plugins.settings."pawsh.command_palette"]`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CommandPaletteConfig {
    /// Ordered command IDs pinned directly onto the top titlebar right toolbar.
    pub pinned_commands: Vec<String>,
}

impl CommandPaletteConfig {
    /// Parses `[plugins.settings."pawsh.command_palette"]` defensively, returning defaults on error.
    #[must_use]
    pub fn from_raw_config(raw: Option<&toml::Value>) -> Self {
        let Some(value) = raw else {
            return Self::default();
        };
        value
            .clone()
            .try_into::<Self>()
            .map_or_default(|cfg| cfg.sanitized())
    }

    /// Serializes this config into a TOML table value suitable for `HostAction::SavePluginConfig`.
    #[must_use]
    pub fn to_toml_value(&self) -> toml::Value {
        toml::Value::try_from(self.sanitized())
            .unwrap_or_else(|_| toml::Value::Table(toml::Table::new()))
    }

    /// Trims, filters non-pinnable IDs, deduplicates preserving order, and caps at [`MAX_PINNED_COMMANDS`].
    #[must_use]
    pub fn sanitized(&self) -> Self {
        let mut out = Vec::with_capacity(self.pinned_commands.len().min(MAX_PINNED_COMMANDS));
        for raw in &self.pinned_commands {
            let id = raw.trim();
            if !is_command_pinnable(id) {
                continue;
            }
            if out.iter().any(|existing: &String| existing == id) {
                continue;
            }
            out.push(id.to_string());
            if out.len() >= MAX_PINNED_COMMANDS {
                break;
            }
        }
        Self {
            pinned_commands: out,
        }
    }

    /// Returns `true` when `cmd_id` is currently pinned to the top bar.
    #[inline]
    #[must_use]
    pub fn is_pinned(&self, cmd_id: &str) -> bool {
        self.pinned_commands.iter().any(|id| id == cmd_id)
    }

    /// Toggles pin state for `cmd_id`.
    ///
    /// Returns `Some(true)` if newly pinned, `Some(false)` if unpinned, or `None` when
    /// `cmd_id` is non-pinnable or the [`MAX_PINNED_COMMANDS`] cap is already full.
    pub fn toggle_pin(&mut self, cmd_id: &str) -> Option<bool> {
        let trimmed = cmd_id.trim();
        if !is_command_pinnable(trimmed) {
            return None;
        }
        if let Some(pos) = self.pinned_commands.iter().position(|id| id == trimmed) {
            self.pinned_commands.remove(pos);
            return Some(false);
        }
        if self.pinned_commands.len() >= MAX_PINNED_COMMANDS {
            return None;
        }
        self.pinned_commands.push(trimmed.to_string());
        Some(true)
    }

    /// Removes `cmd_id` from the pinned list, returning `true` if it was present.
    pub fn unpin(&mut self, cmd_id: &str) -> bool {
        let trimmed = cmd_id.trim();
        let before = self.pinned_commands.len();
        self.pinned_commands.retain(|id| id != trimmed);
        self.pinned_commands.len() != before
    }

    /// Clears all pinned commands, returning `true` if any were removed.
    pub fn clear_pinned(&mut self) -> bool {
        if self.pinned_commands.is_empty() {
            false
        } else {
            self.pinned_commands.clear();
            true
        }
    }
}

/// Plugin-private UI messages routed through [`HostAction::PluginMessage`].
#[derive(Debug)]
pub(crate) enum PaletteMsg {
    FocusInput,
    SetSelection {
        anchor: Option<usize>,
        cursor: usize,
    },
    ClearQuery,
    Close,
    TogglePinCommand(CommandId),
    UnpinCommand(CommandId),
    ExecuteOpenTab(SessionTarget),
    ExecuteSplit(SessionTarget),
    ExecuteCommand(CommandId),
    ExecuteSnippet {
        id: String,
        execute: bool,
    },
    ExecuteLocalTab {
        split: bool,
    },
}

/// Constructs the paired domain (`PawshPlugin`) and GPUI UI (`UiPlugin`) instances for
/// `pawsh.command_palette`.
pub fn create_plugin() -> (Box<dyn PawshPlugin>, Box<dyn UiPlugin>) {
    let config = Arc::new(RwLock::new(CommandPaletteConfig::default()));
    (
        Box::new(CommandPalettePlugin {
            config: Arc::clone(&config),
        }),
        Box::new(CommandPaletteUiPlugin::with_shared_config(config)),
    )
}

/// Zero-UI lifecycle plugin declaring `--open-quick-connect`, `palette.toggle`,
/// `palette.clear_pinned`, and persisted top-bar pinned command configuration.
#[derive(Debug, Default)]
pub struct CommandPalettePlugin {
    config: Arc<RwLock<CommandPaletteConfig>>,
}

impl CommandPalettePlugin {
    pub fn new() -> Self {
        Self::default()
    }
}

impl PawshPlugin for CommandPalettePlugin {
    fn manifest(&self) -> PluginManifest {
        PluginManifest {
            id: PluginId::from(PLUGIN_ID),
            name: "Command Palette",
            version: env!("CARGO_PKG_VERSION"),
            description: "Raycast-style Command Palette & Quick Connect omni-search modal",
            author: "Pawsh",
            category: PluginCategory::Navigation,
            capabilities: CAPABILITIES,
            optional_dependencies: &[],
            enabled_by_default: true,
        }
    }

    fn init(&mut self, ctx: &mut PluginInitContext<'_>) -> PluginResult<()> {
        ctx.register_translations(i18n::BUNDLES);
        ctx.register_cli_flag(
            CLI_FLAG_OPEN_QUICK_CONNECT,
            false,
            "Open the Command Palette / Quick Connect modal on startup",
        )?;
        Ok(())
    }

    fn activate(&mut self, ctx: &mut PluginActivateContext<'_>) -> PluginResult<()> {
        *self.config.write() = CommandPaletteConfig::from_raw_config(ctx.raw_config());
        let mut cmd = CommandSpec::new(
            CMD_TOGGLE_PALETTE,
            PLUGIN_ID,
            "Command Palette & Quick Connect",
        )
        .with_description("Search active commands and quick-connect targets")
        .with_category("Navigation")
        .with_icon(IconName::Command.asset_path())
        .with_keybinding(KeybindingSpec::new("cmd-k", "ctrl-shift-k"))
        .with_keybinding(KeybindingSpec::new("cmd-shift-p", "ctrl-shift-p"))
        .with_shortcut_hints("⌘K", "^⇧K");
        cmd.show_in_palette = false;
        ctx.register_command(cmd)?;
        ctx.register_command(
            CommandSpec::new(CMD_CLEAR_PINNED, PLUGIN_ID, "Unpin All Top-Bar Commands")
                .with_description("Remove all pinned command buttons from the top titlebar")
                .with_category("Navigation")
                .with_icon(IconName::PinOff.asset_path()),
        )?;
        Ok(())
    }

    fn on_config_changed(&mut self, config: &toml::Value) {
        *self.config.write() = CommandPaletteConfig::from_raw_config(Some(config));
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct PaletteCacheKey {
    trimmed_query: String,
    commands_len: usize,
    quick_connect_len: usize,
    has_snippets: bool,
    locale: Locale,
}

/// GPUI 0.3 UI plugin managing the 560px Command Palette modal state, keyboard navigation,
/// clipboard paste, pinned top-bar command buttons, titlebar search trigger, and
/// `--open-quick-connect` startup flag.
#[derive(Debug, Default)]
pub struct CommandPaletteUiPlugin {
    config: Arc<RwLock<CommandPaletteConfig>>,
    query: TextEditState,
    selected: usize,
    input_focused: bool,
    scroll_handle: VirtualScrollHandle,
    scroll_pending: Cell<bool>,
    layout_cache: RefCell<Option<(PaletteCacheKey, Rc<modal::PaletteVirtualLayout>)>>,
}

impl CommandPaletteUiPlugin {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_shared_config(config: Arc<RwLock<CommandPaletteConfig>>) -> Self {
        Self {
            config,
            ..Self::default()
        }
    }

    pub fn pinned_commands(&self) -> Vec<String> {
        self.config.read().pinned_commands.clone()
    }

    pub fn query(&self) -> &str {
        self.query.text()
    }

    pub fn query_state(&self) -> &TextEditState {
        &self.query
    }

    pub fn selected(&self) -> usize {
        self.selected
    }

    pub fn is_input_focused(&self) -> bool {
        self.input_focused
    }

    fn reset_open(&mut self) {
        self.query.clear();
        self.selected = 0;
        self.input_focused = true;
        self.scroll_pending.set(true);
        self.layout_cache.borrow_mut().take();
    }

    /// Marks the palette closed without clearing `query` or `selected` immediately so
    /// host-driven exit animations keep painting the last rendered query/results snapshot
    /// instead of blanking mid-exit. Query and selection are cleared on the next
    /// [`Self::reset_open`].
    fn reset_closed(&mut self) {
        self.input_focused = false;
        self.scroll_pending.set(false);
    }

    fn resolve_cached_layout(
        &self,
        view: &WorkspaceRenderView<'_>,
    ) -> Rc<modal::PaletteVirtualLayout> {
        let trimmed = self.query.text().trim();
        let snippet_provider = resolve_snippet_provider(view.services);
        let key = PaletteCacheKey {
            trimmed_query: trimmed.to_string(),
            commands_len: view.commands.all().len(),
            quick_connect_len: view.quick_connect.len(),
            has_snippets: snippet_provider.is_some(),
            locale: view.i18n.locale(),
        };
        if let Some((cached_key, cached_layout)) = self.layout_cache.borrow().as_ref()
            && *cached_key == key
        {
            return Rc::clone(cached_layout);
        }
        let items = build_palette_items_with_snippets(
            trimmed,
            view.commands,
            view.quick_connect,
            snippet_provider.as_deref(),
            Some(view.i18n.as_ref()),
        );
        let layout = Rc::new(modal::PaletteVirtualLayout::from_items(items));
        *self.layout_cache.borrow_mut() = Some((key, Rc::clone(&layout)));
        layout
    }

    fn overlay_matches(active_overlay: Option<&OverlayId>) -> bool {
        active_overlay.is_some_and(|id| id.as_str() == OVERLAY_ID)
    }

    /// Pure toggle handler usable both from GPUI `handle_command` and headless unit tests.
    pub fn dispatch_toggle(&mut self, active_overlay: Option<&OverlayId>) -> Vec<HostAction> {
        if Self::overlay_matches(active_overlay) {
            self.reset_closed();
            vec![HostAction::CloseOverlay]
        } else {
            self.reset_open();
            vec![HostAction::OpenOverlay(OverlayId::new(OVERLAY_ID))]
        }
    }

    /// Pure CLI flag handler usable both from GPUI `handle_event` and headless unit tests.
    pub fn process_host_event(&mut self, event: &HostEvent) -> Vec<HostAction> {
        if let HostEvent::CliFlag { flag, .. } = event
            && (flag == CLI_FLAG_OPEN_QUICK_CONNECT || flag == "open-quick-connect")
        {
            self.reset_open();
            return vec![HostAction::OpenOverlay(OverlayId::new(OVERLAY_ID))];
        }
        Vec::new()
    }

    /// Pure keyboard handler callable without a live GPUI window.
    pub fn process_key_down(
        &mut self,
        keystroke: &Keystroke,
        active_overlay: Option<&OverlayId>,
        commands: &CommandRegistry,
        providers: &[Arc<dyn QuickConnectProvider>],
    ) -> Option<Vec<HostAction>> {
        self.process_key_down_i18n(keystroke, active_overlay, commands, providers, None)
    }

    /// Locale-aware keyboard handler matching both English and localized command labels.
    pub fn process_key_down_i18n(
        &mut self,
        keystroke: &Keystroke,
        active_overlay: Option<&OverlayId>,
        commands: &CommandRegistry,
        providers: &[Arc<dyn QuickConnectProvider>],
        i18n: Option<&I18nSnapshot>,
    ) -> Option<Vec<HostAction>> {
        self.process_key_down_with_snippets(
            keystroke,
            active_overlay,
            commands,
            providers,
            None,
            i18n,
        )
    }

    /// Full keyboard handler including optional [`SnippetProvider`] fuzzy search results.
    pub fn process_key_down_with_snippets(
        &mut self,
        keystroke: &Keystroke,
        active_overlay: Option<&OverlayId>,
        commands: &CommandRegistry,
        providers: &[Arc<dyn QuickConnectProvider>],
        snippet_provider: Option<&dyn SnippetProvider>,
        i18n: Option<&I18nSnapshot>,
    ) -> Option<Vec<HostAction>> {
        self.process_key_down_with_options(
            keystroke,
            active_overlay,
            commands,
            providers,
            snippet_provider,
            i18n,
            true,
        )
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "palette keyboard processor threads keystroke, overlay, registries, snippets, i18n, and split capability"
    )]
    pub(crate) fn process_key_down_with_options(
        &mut self,
        keystroke: &Keystroke,
        active_overlay: Option<&OverlayId>,
        commands: &CommandRegistry,
        providers: &[Arc<dyn QuickConnectProvider>],
        snippet_provider: Option<&dyn SnippetProvider>,
        i18n: Option<&I18nSnapshot>,
        split_enabled: bool,
    ) -> Option<Vec<HostAction>> {
        if !Self::overlay_matches(active_overlay) {
            return None;
        }

        let key = keystroke.key.as_str();
        let mods = &keystroke.modifiers;

        if key == "escape" {
            self.reset_closed();
            return Some(vec![HostAction::CloseOverlay]);
        }

        let items = build_palette_items_with_snippets(
            self.query.text(),
            commands,
            providers,
            snippet_provider,
            i18n,
        );

        // Downward navigation (`↓`, `Ctrl+N`, `Tab`)
        if key == "down"
            || (key == "n" && mods.control && !mods.platform)
            || (key == "tab" && !mods.shift)
        {
            if !items.is_empty() {
                self.selected = (self.selected + 1) % items.len();
                self.scroll_pending.set(true);
            }
            return Some(vec![HostAction::NotifyPluginUi]);
        }

        // Upward navigation (`↑`, `Ctrl+P`, `Shift+Tab`)
        if key == "up"
            || (key == "p" && mods.control && !mods.platform)
            || (key == "tab" && mods.shift)
        {
            if !items.is_empty() {
                self.selected = if self.selected == 0 {
                    items.len() - 1
                } else {
                    self.selected - 1
                };
                self.scroll_pending.set(true);
            }
            return Some(vec![HostAction::NotifyPluginUi]);
        }

        // Page navigation (`PageUp` / `PageDown`)
        if key == "pageup" && !mods.control && !mods.platform && !mods.alt {
            if !items.is_empty() {
                self.selected = self.selected.saturating_sub(6);
                self.scroll_pending.set(true);
            }
            return Some(vec![HostAction::NotifyPluginUi]);
        }
        if key == "pagedown" && !mods.control && !mods.platform && !mods.alt {
            if !items.is_empty() {
                self.selected = (self.selected + 6).min(items.len() - 1);
                self.scroll_pending.set(true);
            }
            return Some(vec![HostAction::NotifyPluginUi]);
        }

        // Submit (`Enter` / `Shift+Enter`)
        if key == "enter" {
            if let Some(item) = items.get(self.selected).or_else(|| items.first()) {
                let actions = Self::execute_item(item, mods.shift && split_enabled);
                self.reset_closed();
                return Some(actions);
            }
            // Consume Enter while modal is open even if the filtered list is empty.
            return Some(Vec::new());
        }

        // Clear query (`Ctrl+U`)
        if key == "u" && mods.control && !mods.platform {
            if !self.query.is_empty() {
                self.query.clear();
                self.selected = 0;
                self.scroll_pending.set(true);
                return Some(vec![HostAction::NotifyPluginUi]);
            }
            return Some(Vec::new());
        }

        // Select all (`Ctrl+A` / `Cmd+A`)
        let primary = if cfg!(target_os = "macos") {
            mods.platform && !mods.control && !mods.alt
        } else {
            mods.control && !mods.platform && !mods.alt
        };
        if primary && !mods.shift && key == "a" {
            self.query.select_all();
            self.input_focused = true;
            return Some(vec![HostAction::NotifyPluginUi]);
        }

        // Caret & selection movement (`Left` / `Right` / `Home` / `End` + `Shift` / word-jump)
        let word_mod = if cfg!(target_os = "macos") {
            mods.alt && !mods.platform && !mods.control
        } else {
            mods.control && !mods.platform && !mods.alt
        };
        if !mods.function && (!mods.platform || cfg!(target_os = "macos")) {
            #[cfg(target_os = "macos")]
            if mods.platform && !mods.control && !mods.alt {
                match key {
                    "left" => {
                        self.query.move_home(mods.shift);
                        return Some(vec![HostAction::NotifyPluginUi]);
                    }
                    "right" => {
                        self.query.move_end(mods.shift);
                        return Some(vec![HostAction::NotifyPluginUi]);
                    }
                    "backspace" => {
                        if self.query.delete_to_line_start() {
                            self.selected = 0;
                            self.scroll_pending.set(true);
                            return Some(vec![HostAction::NotifyPluginUi]);
                        }
                        return Some(Vec::new());
                    }
                    _ => {}
                }
            }

            if !mods.platform && (!mods.alt || cfg!(target_os = "macos")) {
                match key {
                    "left" => {
                        self.query.move_left(mods.shift, word_mod);
                        return Some(vec![HostAction::NotifyPluginUi]);
                    }
                    "right" => {
                        self.query.move_right(mods.shift, word_mod);
                        return Some(vec![HostAction::NotifyPluginUi]);
                    }
                    "home" => {
                        self.query.move_home(mods.shift);
                        return Some(vec![HostAction::NotifyPluginUi]);
                    }
                    "end" => {
                        self.query.move_end(mods.shift);
                        return Some(vec![HostAction::NotifyPluginUi]);
                    }
                    "backspace" => {
                        let changed = if word_mod {
                            self.query.delete_word_backward()
                        } else {
                            self.query.backspace()
                        };
                        if changed {
                            self.selected = 0;
                            self.scroll_pending.set(true);
                            return Some(vec![HostAction::NotifyPluginUi]);
                        }
                        return Some(Vec::new());
                    }
                    "delete" => {
                        let changed = if word_mod {
                            self.query.delete_word_forward()
                        } else {
                            self.query.delete()
                        };
                        if changed {
                            self.selected = 0;
                            self.scroll_pending.set(true);
                            return Some(vec![HostAction::NotifyPluginUi]);
                        }
                        return Some(Vec::new());
                    }
                    _ => {}
                }
            }
        }

        // Let remaining global Cmd/Ctrl shortcuts (e.g. Cmd+K toggle, Cmd+V paste) pass through to GPUI.
        if mods.platform || mods.control {
            return None;
        }

        // Printable text insertion (replaces active selection)
        let text_to_insert: Option<&str> = if let Some(ch) = keystroke.key_char.as_deref() {
            if !ch.is_empty() && !ch.chars().all(char::is_control) {
                Some(ch)
            } else {
                None
            }
        } else if key == "space" {
            Some(" ")
        } else if key.chars().count() == 1 && !mods.alt {
            Some(key)
        } else {
            None
        };

        if let Some(text) = text_to_insert {
            self.query.insert_str(text);
            self.selected = 0;
            self.input_focused = true;
            self.scroll_pending.set(true);
            return Some(vec![HostAction::NotifyPluginUi]);
        }

        // Swallow remaining non-shortcut keys so nothing leaks into the terminal behind the modal.
        Some(Vec::new())
    }

    /// Pure paste handler callable without a live GPUI window.
    pub fn process_paste(
        &mut self,
        text: &str,
        active_overlay: Option<&OverlayId>,
    ) -> Option<Vec<HostAction>> {
        if !Self::overlay_matches(active_overlay) {
            return None;
        }
        let cleaned = sanitize_pasted_query(text);
        if cleaned.is_empty() {
            return Some(Vec::new());
        }
        self.query.insert_str(&cleaned);
        self.selected = 0;
        self.input_focused = true;
        self.scroll_pending.set(true);
        Some(vec![HostAction::NotifyPluginUi])
    }

    /// Pure text input handler for keyboard typing and IME commits (preserves spaces).
    pub fn process_text_input(
        &mut self,
        text: &str,
        active_overlay: Option<&OverlayId>,
    ) -> Option<Vec<HostAction>> {
        if !Self::overlay_matches(active_overlay) {
            return None;
        }
        let mut cleaned = String::with_capacity(text.len());
        for ch in text.chars() {
            if matches!(ch, '\r' | '\n' | '\t') {
                cleaned.push(' ');
            } else if !ch.is_control() {
                cleaned.push(ch);
            }
        }
        if cleaned.is_empty() {
            return Some(Vec::new());
        }
        self.query.insert_str(&cleaned);
        self.selected = 0;
        self.input_focused = true;
        self.scroll_pending.set(true);
        Some(vec![HostAction::NotifyPluginUi])
    }

    fn execute_item(item: &PaletteItem, in_split: bool) -> Vec<HostAction> {
        match item {
            PaletteItem::QuickConnect(entry) => {
                let open_action = if in_split {
                    HostAction::SplitActive {
                        direction: SplitDirection::Horizontal,
                        target: Some(entry.target.clone()),
                    }
                } else {
                    HostAction::OpenTab(entry.target.clone())
                };
                vec![HostAction::CloseOverlay, open_action]
            }
            PaletteItem::Command(spec) => {
                vec![
                    HostAction::CloseOverlay,
                    HostAction::InvokeCommand(spec.id.clone()),
                ]
            }
            PaletteItem::Snippet(snippet) => {
                vec![
                    HostAction::CloseOverlay,
                    HostAction::InvokeCommand(snippet_launch_command_id(snippet, in_split)),
                ]
            }
            PaletteItem::OpenLocalTab => {
                let open_action = if in_split {
                    HostAction::SplitActive {
                        direction: SplitDirection::Horizontal,
                        target: Some(SessionTarget::local_default()),
                    }
                } else {
                    HostAction::OpenLocalTab
                };
                vec![HostAction::CloseOverlay, open_action]
            }
        }
    }
}

fn sanitize_pasted_query(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut last_was_space = false;
    for ch in raw.chars() {
        if matches!(ch, '\r' | '\n' | '\t') {
            if !out.is_empty() && !last_was_space {
                out.push(' ');
                last_was_space = true;
            }
        } else if !ch.is_control() {
            out.push(ch);
            last_was_space = ch == ' ';
        }
    }
    out.trim_end().to_string()
}

impl UiPlugin for CommandPaletteUiPlugin {
    fn id(&self) -> PluginId {
        PluginId::from(PLUGIN_ID)
    }

    fn capabilities(&self) -> PluginCapabilities {
        CAPABILITIES
    }

    fn priority(&self) -> i32 {
        10
    }

    fn subscribed_events(&self) -> HookFlags {
        // Only handles `HostEvent::CliFlag`, which `UiExtensionRegistry` always dispatches
        // unconditionally because `ui_event_hook_flag(&HostEvent::CliFlag)` returns `None`.
        HookFlags::empty()
    }

    fn wants_input(&self, view: &WorkspaceRenderView<'_>) -> bool {
        Self::overlay_matches(view.active_overlay)
    }

    fn on_deactivate(&mut self, _window: &mut Window, _cx: &mut App) -> Vec<HostAction> {
        let was_active = self.input_focused;
        self.reset_closed();
        self.query.clear();
        self.selected = 0;
        if was_active {
            vec![HostAction::CloseOverlay]
        } else {
            Vec::new()
        }
    }

    fn handle_message(
        &mut self,
        msg: Box<dyn Any>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        let Ok(msg) = msg.downcast::<PaletteMsg>() else {
            return Vec::new();
        };
        match *msg {
            PaletteMsg::FocusInput => {
                self.input_focused = true;
                vec![HostAction::NotifyPluginUi]
            }
            PaletteMsg::SetSelection { anchor, cursor } => {
                self.input_focused = true;
                self.query.set_selection(anchor, cursor);
                vec![HostAction::NotifyPluginUi]
            }
            PaletteMsg::ClearQuery => {
                self.query.clear();
                self.selected = 0;
                self.input_focused = true;
                self.scroll_pending.set(true);
                vec![HostAction::NotifyPluginUi]
            }
            PaletteMsg::Close => {
                self.reset_closed();
                vec![HostAction::CloseOverlay]
            }
            PaletteMsg::TogglePinCommand(cmd_id) => {
                let updated = {
                    let mut cfg = self.config.write();
                    cfg.toggle_pin(cmd_id.as_str()).map(|_| cfg.clone())
                };
                updated.map_or_else(Vec::new, |cfg| {
                    HostAction::save_plugin_config_and_notify(PLUGIN_ID, cfg.to_toml_value())
                })
            }
            PaletteMsg::UnpinCommand(cmd_id) => {
                let updated = {
                    let mut cfg = self.config.write();
                    cfg.unpin(cmd_id.as_str()).then(|| cfg.clone())
                };
                updated.map_or_else(Vec::new, |cfg| {
                    HostAction::save_plugin_config_and_notify(PLUGIN_ID, cfg.to_toml_value())
                })
            }
            PaletteMsg::ExecuteOpenTab(target) => {
                self.reset_closed();
                vec![HostAction::CloseOverlay, HostAction::OpenTab(target)]
            }
            PaletteMsg::ExecuteSplit(target) => {
                self.reset_closed();
                vec![
                    HostAction::CloseOverlay,
                    HostAction::SplitActive {
                        direction: SplitDirection::Horizontal,
                        target: Some(target),
                    },
                ]
            }
            PaletteMsg::ExecuteCommand(cmd_id) => {
                self.reset_closed();
                vec![HostAction::CloseOverlay, HostAction::InvokeCommand(cmd_id)]
            }
            PaletteMsg::ExecuteSnippet { id, execute } => {
                self.reset_closed();
                let mode = if execute { "execute" } else { "insert" };
                vec![
                    HostAction::CloseOverlay,
                    HostAction::InvokeCommand(CommandId::from(format!(
                        "{CMD_SNIPPET_LAUNCH_PREFIX}{mode}:{id}"
                    ))),
                ]
            }
            PaletteMsg::ExecuteLocalTab { split } => {
                self.reset_closed();
                let open_action = if split {
                    HostAction::SplitActive {
                        direction: SplitDirection::Horizontal,
                        target: Some(SessionTarget::local_default()),
                    }
                } else {
                    HostAction::OpenLocalTab
                };
                vec![HostAction::CloseOverlay, open_action]
            }
        }
    }

    fn handle_event(
        &mut self,
        event: &HostEvent,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        self.process_host_event(event)
    }

    fn handle_command(
        &mut self,
        command_id: &CommandId,
        view: &WorkspaceRenderView<'_>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        match command_id.as_str() {
            CMD_TOGGLE_PALETTE => self.dispatch_toggle(view.active_overlay),
            CMD_CLEAR_PINNED => {
                let updated = {
                    let mut cfg = self.config.write();
                    cfg.clear_pinned().then(|| cfg.clone())
                };
                updated.map_or_else(Vec::new, |cfg| {
                    HostAction::save_plugin_config_and_notify(PLUGIN_ID, cfg.to_toml_value())
                })
            }
            _ => Vec::new(),
        }
    }

    fn handle_key_down(
        &mut self,
        keystroke: &Keystroke,
        view: &WorkspaceRenderView<'_>,
        _window: &mut Window,
        cx: &mut App,
    ) -> Option<Vec<HostAction>> {
        if !Self::overlay_matches(view.active_overlay) {
            return None;
        }

        // First let `TextEditState` handle native clipboard (`Ctrl/Cmd+C/V/X/A`), selection,
        // caret navigation, and word deletion while keeping `Escape`/`Enter`/`Up`/`Down`/`Tab`
        // and global toggle shortcuts (`Cmd+K`/`Ctrl+Shift+K`) flowing to palette logic below.
        match self.query.handle_keystroke(keystroke, cx, false) {
            TextEditOutcome::TextChanged => {
                self.selected = 0;
                self.input_focused = true;
                self.scroll_pending.set(true);
                return Some(vec![HostAction::NotifyPluginUi]);
            }
            TextEditOutcome::SelectionChanged => {
                self.input_focused = true;
                return Some(vec![HostAction::NotifyPluginUi]);
            }
            TextEditOutcome::Ignored => {}
        }

        let snippet_provider = resolve_snippet_provider(view.services);
        let split_enabled = view.is_plugin_active("pawsh.split_panes");
        self.process_key_down_with_options(
            keystroke,
            view.active_overlay,
            view.commands,
            view.quick_connect,
            snippet_provider.as_deref(),
            Some(view.i18n.as_ref()),
            split_enabled,
        )
    }

    fn handle_copy(&self, view: &WorkspaceRenderView<'_>) -> Option<String> {
        if !Self::overlay_matches(view.active_overlay) {
            return None;
        }
        Some(self.query.copy_text(false).unwrap_or_default())
    }

    fn handle_paste(
        &mut self,
        text: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Option<Vec<HostAction>> {
        self.process_paste(text, view.active_overlay)
    }

    fn handle_text_input(
        &mut self,
        text: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Option<Vec<HostAction>> {
        self.process_text_input(text, view.active_overlay)
    }

    fn titlebar_buttons(&self) -> Vec<TitlebarButtonDescriptor> {
        vec![TitlebarButtonDescriptor {
            id: TITLEBAR_BTN_SEARCH.to_string(),
            owner: self.id(),
            slot: TitlebarSlot::Right,
            label: i18n::PaletteKey::TitlebarSearchLabel.key().to_string(),
            icon_path: Some(IconName::Search.asset_path().to_string()),
        }]
    }

    fn render_titlebar_slot(
        &self,
        slot: TitlebarSlot,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Vec<AnyElement> {
        self.render_titlebar_slot_filtered(slot, view, &[], sink)
    }

    fn render_titlebar_slot_filtered(
        &self,
        slot: TitlebarSlot,
        view: &WorkspaceRenderView<'_>,
        hidden_buttons: &[String],
        sink: &HostActionSink,
    ) -> Vec<AnyElement> {
        match slot {
            TitlebarSlot::Right => {
                let pinned = self.config.read().pinned_commands.clone();
                let mut items = modal::render_titlebar_pinned_commands(&pinned, view, sink);
                if !hidden_buttons.iter().any(|h| h == TITLEBAR_BTN_SEARCH) {
                    items.push(modal::render_titlebar_search_button(view, sink));
                }
                items
            }
            TitlebarSlot::Left => Vec::new(),
        }
    }

    fn render_overlay(
        &self,
        overlay_id: &OverlayId,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if overlay_id.as_str() != OVERLAY_ID {
            return None;
        }
        let pinned = self.config.read().pinned_commands.clone();
        let layout = self.resolve_cached_layout(view);
        Some(modal::render_command_palette_modal_cached(
            &self.query,
            &layout,
            self.selected,
            self.input_focused,
            &pinned,
            Some((&self.scroll_handle, &self.scroll_pending)),
            view,
            sink,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search::build_palette_items_i18n;
    use gpui_kit::Modifiers;
    use pawsh_plugin_api::{PluginHost, QuickConnectEntry};
    use std::path::PathBuf;

    struct DirectTestProvider;

    impl QuickConnectProvider for DirectTestProvider {
        fn provider_id(&self) -> &'static str {
            "ssh"
        }

        fn parse_direct_target(&self, query: &str) -> Option<QuickConnectEntry> {
            let q = query.trim();
            if q.contains('@') && !q.ends_with('@') {
                let mut target = SessionTarget::custom("ssh", q, &q).unwrap();
                target.subtitle = Some(q.to_string());
                target.icon_path = Some("icons/server.svg".to_string());
                return Some(QuickConnectEntry {
                    id: format!("direct:{q}"),
                    provider_id: "ssh".to_string(),
                    title: format!("Connect to {q}"),
                    subtitle: q.to_string(),
                    badge: Some("Quick SSH".to_string()),
                    icon_path: Some("icons/zap.svg".to_string()),
                    color_tag: None,
                    favorite: false,
                    is_direct: true,
                    target,
                    edit_command: None,
                    delete_command: None,
                });
            }
            None
        }

        fn search_entries(&self, _query: &str) -> Vec<QuickConnectEntry> {
            Vec::new()
        }
    }

    fn ks(key: &str, key_char: Option<&str>) -> Keystroke {
        Keystroke {
            modifiers: Modifiers::default(),
            key: key.to_string(),
            key_char: key_char.map(str::to_string),
        }
    }

    fn ks_shift(key: &str) -> Keystroke {
        Keystroke {
            modifiers: Modifiers {
                shift: true,
                ..Modifiers::default()
            },
            key: key.to_string(),
            key_char: None,
        }
    }

    #[test]
    fn plugin_host_registers_cli_flag_and_dual_keybindings() {
        let (domain, ui) = create_plugin();
        assert_eq!(ui.id(), PluginId::from(PLUGIN_ID));
        assert_eq!(ui.capabilities(), CAPABILITIES);
        assert_eq!(ui.subscribed_events(), HookFlags::empty());

        let mut host = PluginHost::new();
        let id = host.register(domain).expect("register palette");
        assert!(
            host.cli_flags()
                .iter()
                .any(|f| f.flag == CLI_FLAG_OPEN_QUICK_CONNECT && !f.takes_value)
        );

        host.activate_configured(
            &pawsh_plugin_api::PluginsConfig::default(),
            &PathBuf::from("/tmp"),
        );
        assert!(host.is_active(&id));
        let spec = host
            .commands()
            .get(&CommandId::from(CMD_TOGGLE_PALETTE))
            .expect("palette.toggle registered");
        assert_eq!(spec.keybindings.len(), 2);
        assert!(!spec.show_in_palette);

        host.deactivate_plugin(&id).expect("deactivate palette");
        assert_eq!(host.commands().all(), []);
    }

    #[test]
    fn keyboard_navigation_command_dispatch_and_empty_provider_fallback() {
        let mut ui = CommandPaletteUiPlugin::new();
        let mut cmds = CommandRegistry::new();
        cmds.register(CommandSpec::new(
            "status_bar.toggle",
            "pawsh.status_bar",
            "Toggle Status Bar",
        ));

        let closed_key = ui.process_key_down(&ks("a", Some("a")), None, &cmds, &[]);
        assert!(closed_key.is_none(), "must not hijack keys when closed");

        // Toggle open
        let open_actions = ui.dispatch_toggle(None);
        assert!(matches!(
            open_actions.as_slice(),
            [HostAction::OpenOverlay(id)] if id.as_str() == OVERLAY_ID
        ));
        let active = OverlayId::new(OVERLAY_ID);

        // Item 0 is fallback New Local Tab, item 1 is Toggle Status Bar
        let down = ui.process_key_down(&ks("down", None), Some(&active), &cmds, &[]);
        assert!(down.is_some());
        assert_eq!(ui.selected(), 1);

        // Pressing Enter runs Toggle Status Bar
        let run = ui
            .process_key_down(&ks("enter", None), Some(&active), &cmds, &[])
            .expect("enter consumed");
        assert!(matches!(
            run.as_slice(),
            [
                HostAction::CloseOverlay,
                HostAction::InvokeCommand(id)
            ] if id.as_str() == "status_bar.toggle"
        ));

        // Open again and press Enter immediately -> opens local tab cleanly with zero providers
        ui.dispatch_toggle(None);
        let open_local = ui
            .process_key_down(&ks("enter", None), Some(&active), &cmds, &[])
            .expect("enter opens local tab");
        assert!(matches!(
            open_local.as_slice(),
            [HostAction::CloseOverlay, HostAction::OpenLocalTab]
        ));
    }

    #[test]
    fn paste_direct_connect_dispatch_and_shift_enter_split() {
        let mut ui = CommandPaletteUiPlugin::new();
        let cmds = CommandRegistry::new();
        let providers: Vec<Arc<dyn QuickConnectProvider>> = vec![Arc::new(DirectTestProvider)];
        let active = OverlayId::new(OVERLAY_ID);

        // Paste cleans trailing newline and populates query
        assert!(ui.process_paste("ubuntu@10.0.1.42\n", None).is_none());
        ui.dispatch_toggle(None);
        let pasted = ui
            .process_paste("ubuntu@10.0.1.42\n", Some(&active))
            .expect("paste consumed when open");
        assert!(matches!(pasted.as_slice(), [HostAction::NotifyPluginUi]));
        assert_eq!(ui.query(), "ubuntu@10.0.1.42");

        // Enter dispatches OpenTab with parsed SessionTarget and retains snapshot until reopen
        let connect = ui
            .process_key_down(&ks("enter", None), Some(&active), &cmds, &providers)
            .expect("enter connects");
        assert!(matches!(
            connect.as_slice(),
            [HostAction::CloseOverlay, HostAction::OpenTab(target)]
                if target.transport_id == "ssh" && target.label == "ubuntu@10.0.1.42"
        ));
        assert_eq!(ui.query(), "ubuntu@10.0.1.42");
        assert!(!ui.is_input_focused());

        // Reopening clears the retained snapshot before the next paste
        ui.dispatch_toggle(None);
        assert_eq!(ui.query(), "");
        assert!(ui.is_input_focused());

        // Shift+Enter dispatches SplitActive with target
        ui.process_paste("admin@prod.internal", Some(&active));
        let split_connect = ui
            .process_key_down(&ks_shift("enter"), Some(&active), &cmds, &providers)
            .expect("shift+enter connects in split");
        assert!(matches!(
            split_connect.as_slice(),
            [
                HostAction::CloseOverlay,
                HostAction::SplitActive {
                    direction: SplitDirection::Horizontal,
                    target: Some(target),
                }
            ] if target.transport_id == "ssh" && target.label == "admin@prod.internal"
        ));
    }

    #[test]
    fn cli_flag_and_escape_lifecycle() {
        let mut ui = CommandPaletteUiPlugin::new();
        let cmds = CommandRegistry::new();
        let active = OverlayId::new(OVERLAY_ID);

        let cli_actions = ui.process_host_event(&HostEvent::CliFlag {
            flag: CLI_FLAG_OPEN_QUICK_CONNECT.to_string(),
            value: None,
        });
        assert!(matches!(
            cli_actions.as_slice(),
            [HostAction::OpenOverlay(id)] if id.as_str() == OVERLAY_ID
        ));
        assert!(ui.is_input_focused());

        ui.process_key_down(&ks("x", Some("x")), Some(&active), &cmds, &[]);
        ui.process_key_down(&ks("y", Some("y")), Some(&active), &cmds, &[]);
        assert_eq!(ui.query(), "xy");

        // Backspace removes last char
        ui.process_key_down(&ks("backspace", None), Some(&active), &cmds, &[]);
        assert_eq!(ui.query(), "x");

        // Ctrl+U clears the entire query
        let ctrl_u = Keystroke {
            modifiers: Modifiers {
                control: true,
                ..Modifiers::default()
            },
            key: "u".to_string(),
            key_char: None,
        };
        ui.process_key_down(&ctrl_u, Some(&active), &cmds, &[]);
        assert_eq!(ui.query(), "");

        // Global Cmd+K shortcut passes through (returns None) so GPUI can toggle close
        let cmd_k = Keystroke {
            modifiers: Modifiers {
                platform: true,
                ..Modifiers::default()
            },
            key: "k".to_string(),
            key_char: None,
        };
        assert!(
            ui.process_key_down(&cmd_k, Some(&active), &cmds, &[])
                .is_none()
        );

        let esc = ui
            .process_key_down(&ks("escape", None), Some(&active), &cmds, &[])
            .expect("esc closes");
        assert!(matches!(esc.as_slice(), [HostAction::CloseOverlay]));
        assert_eq!(ui.query(), "");
        assert!(!ui.is_input_focused());
    }

    #[test]
    fn reset_closed_retains_query_and_results_until_reset_open() {
        let mut ui = CommandPaletteUiPlugin::new();
        let mut cmds = CommandRegistry::new();
        cmds.register(CommandSpec::new(
            "split.right",
            "pawsh.split_panes",
            "Split Right",
        ));
        cmds.register(CommandSpec::new(
            "split.down",
            "pawsh.split_panes",
            "Split Down",
        ));
        let active = OverlayId::new(OVERLAY_ID);

        // Open and type a filter query, then move selection to item 1
        let open_actions = ui.dispatch_toggle(None);
        assert!(matches!(
            open_actions.as_slice(),
            [HostAction::OpenOverlay(id)] if id.as_str() == OVERLAY_ID
        ));
        assert!(ui.is_input_focused());

        ui.process_paste("split", Some(&active));
        assert_eq!(ui.query(), "split");
        let items_before_close = build_palette_items_i18n(ui.query(), &cmds, &[], None);
        assert_eq!(items_before_close.len(), 2);

        ui.process_key_down(&ks("down", None), Some(&active), &cmds, &[]);
        assert_eq!(ui.selected(), 1);

        // Closing via Escape unfocuses input and stops key interception when overlay closes,
        // while retaining the last query, selection, and results for exit animations.
        let esc = ui
            .process_key_down(&ks("escape", None), Some(&active), &cmds, &[])
            .expect("esc closes");
        assert!(matches!(esc.as_slice(), [HostAction::CloseOverlay]));
        assert!(!ui.is_input_focused());
        assert_eq!(ui.query(), "split");
        assert_eq!(ui.selected(), 1);
        assert_eq!(
            build_palette_items_i18n(ui.query(), &cmds, &[], None).len(),
            2
        );
        assert!(
            ui.process_key_down(&ks("a", Some("a")), None, &cmds, &[])
                .is_none(),
            "must not intercept keys once overlay is closed"
        );

        // Re-opening calls reset_open(), clearing query and selection cleanly
        let reopen = ui.dispatch_toggle(None);
        assert!(matches!(
            reopen.as_slice(),
            [HostAction::OpenOverlay(id)] if id.as_str() == OVERLAY_ID
        ));
        assert_eq!(ui.query(), "");
        assert_eq!(ui.selected(), 0);
        assert!(ui.is_input_focused());
    }

    #[test]
    fn i18n_bundles_have_en_zh_parity_and_support_chinese_command_search() {
        pawsh_core::assert_catalog_valid!(i18n::PaletteKey);
        pawsh_core::assert_catalog_valid!(i18n::PaletteCmdKey);

        let en_keys: std::collections::BTreeSet<String> = i18n::BUNDLE_EN
            .collect_entries()
            .into_iter()
            .map(|(k, _)| k)
            .collect();
        let zh_keys: std::collections::BTreeSet<String> = i18n::BUNDLE_ZH_CN
            .collect_entries()
            .into_iter()
            .map(|(k, _)| k)
            .collect();
        assert_eq!(en_keys, zh_keys);

        let cmd_en: std::collections::BTreeSet<String> = i18n::CMD_BUNDLE_EN
            .collect_entries()
            .into_iter()
            .map(|(k, _)| k)
            .collect();
        let cmd_zh: std::collections::BTreeSet<String> = i18n::CMD_BUNDLE_ZH_CN
            .collect_entries()
            .into_iter()
            .map(|(k, _)| k)
            .collect();
        assert_eq!(cmd_en, cmd_zh);

        let (domain, _) = create_plugin();
        let mut host = PluginHost::new();
        host.register(domain).unwrap();
        host.i18n().register_bundles(
            &PluginId::from("test.ext"),
            &[pawsh_core::TranslationBundle::new(
                "cmd",
                Locale::ZhCn,
                &[("split.right.title", "向右分屏")],
            )],
        );
        host.i18n().set_locale(Locale::ZhCn);
        let zh_snap = host.i18n().snapshot();

        let mut cmds = CommandRegistry::new();
        cmds.register(CommandSpec::new(
            "split.right",
            "pawsh.split_panes",
            "Split Right",
        ));

        let items = build_palette_items_i18n("分屏", &cmds, &[], Some(&zh_snap));
        assert!(items.iter().any(|item| matches!(
            item,
            PaletteItem::Command(spec) if spec.id.as_str() == "split.right"
        )));
    }

    #[test]
    fn text_input_preserves_spaces_while_paste_keeps_trim_end() {
        let mut ui = CommandPaletteUiPlugin::new();
        let overlay = OverlayId::new(OVERLAY_ID);

        assert!(ui.process_text_input("split", Some(&overlay)).is_some());
        assert!(ui.process_text_input(" ", Some(&overlay)).is_some());
        assert!(ui.process_text_input("right", Some(&overlay)).is_some());
        assert_eq!(ui.query(), "split right");

        // CJK IME commit with trailing space must remain intact.
        assert!(ui.process_text_input(" 分屏 ", Some(&overlay)).is_some());
        assert_eq!(ui.query(), "split right 分屏 ");

        // Paste continues to trim trailing spaces as before.
        ui.query.clear();
        assert!(ui.process_paste("split   ", Some(&overlay)).is_some());
        assert_eq!(ui.query(), "split");
    }

    #[test]
    fn query_selection_copy_and_replace_via_paste_and_ime_work() {
        let mut ui = CommandPaletteUiPlugin::new();
        let overlay = OverlayId::new(OVERLAY_ID);

        assert!(
            ui.process_text_input("hello world", Some(&overlay))
                .is_some()
        );
        ui.query.set_selection(Some(6), 11);
        assert_eq!(ui.query.copy_text(false).as_deref(), Some("world"));

        // Paste replaces active selection
        assert!(ui.process_paste("pawsh", Some(&overlay)).is_some());
        assert_eq!(ui.query(), "hello pawsh");

        // Select all + IME input replaces entire buffer cleanly
        ui.query.select_all();
        assert_eq!(ui.query.copy_text(false).as_deref(), Some("hello pawsh"));
        assert!(ui.process_text_input("分屏", Some(&overlay)).is_some());
        assert_eq!(ui.query(), "分屏");
    }

    #[test]
    fn shift_enter_falls_back_to_open_tab_when_split_panes_disabled() {
        let mut ui = CommandPaletteUiPlugin::new();
        let cmds = CommandRegistry::new();
        let providers: Vec<Arc<dyn QuickConnectProvider>> = vec![Arc::new(DirectTestProvider)];
        let active = OverlayId::new(OVERLAY_ID);

        ui.dispatch_toggle(None);
        ui.process_paste("admin@prod.internal", Some(&active));
        let actions = ui
            .process_key_down_with_options(
                &ks_shift("enter"),
                Some(&active),
                &cmds,
                &providers,
                None,
                None,
                false,
            )
            .expect("shift+enter opens tab when split_panes disabled");
        assert!(matches!(
            actions.as_slice(),
            [HostAction::CloseOverlay, HostAction::OpenTab(target)]
                if target.transport_id == "ssh" && target.label == "admin@prod.internal"
        ));
    }

    #[test]
    fn command_palette_config_sanitizes_dedups_and_enforces_limit() {
        let mut cfg = CommandPaletteConfig {
            pinned_commands: vec![
                "  split.right  ".to_string(),
                String::new(),
                CMD_TOGGLE_PALETTE.to_string(),
                CMD_CLEAR_PINNED.to_string(),
                "split.right".to_string(),
                "core.new_tab".to_string(),
            ],
        };
        cfg = cfg.sanitized();
        assert_eq!(cfg.pinned_commands, vec!["split.right", "core.new_tab"]);
        assert!(cfg.is_pinned("split.right"));
        assert!(!cfg.is_pinned(CMD_TOGGLE_PALETTE));

        let raw = cfg.to_toml_value();
        let parsed = CommandPaletteConfig::from_raw_config(Some(&raw));
        assert_eq!(parsed, cfg);

        assert_eq!(cfg.toggle_pin(CMD_TOGGLE_PALETTE), None);
        assert_eq!(cfg.toggle_pin("core.new_tab"), Some(false));
        assert_eq!(cfg.pinned_commands, vec!["split.right"]);

        for idx in 1..MAX_PINNED_COMMANDS {
            assert_eq!(cfg.toggle_pin(&format!("cmd.{idx}")), Some(true));
        }
        assert_eq!(cfg.pinned_commands.len(), MAX_PINNED_COMMANDS);
        assert_eq!(cfg.toggle_pin("cmd.overflow"), None);
        assert!(cfg.unpin("split.right"));
        assert_eq!(cfg.toggle_pin("cmd.overflow"), Some(true));
        assert!(cfg.clear_pinned());
        assert!(!cfg.clear_pinned());
    }

    #[gpui_kit::test]
    fn pin_and_unpin_messages_persist_without_closing_palette_and_skip_disabled_commands(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        struct EmptyView;
        impl gpui_kit::Render for EmptyView {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut gpui_kit::Context<Self>,
            ) -> impl gpui_kit::IntoElement {
                gpui_kit::div()
            }
        }
        let (mut domain, mut ui) = create_plugin();
        let host = PluginHost::new();
        let mut cmds = CommandRegistry::new();
        cmds.register(CommandSpec::new(
            "split.right",
            "pawsh.split_panes",
            "Split Right",
        ));

        let raw_toml: toml::Value =
            toml::from_str(r#"pinned_commands = ["split.right", "disabled.plugin.cmd"]"#).unwrap();
        domain.on_config_changed(&raw_toml);

        let win = cx.add_window(|_, _| EmptyView);
        let theme = pawsh_ui::ResolvedTheme::core_default();
        let motion = pawsh_ui::MotionPolicy::instant();
        let i18n = host.i18n().snapshot();
        let services = pawsh_plugin_api::ServiceRegistry::new();
        let sink: HostActionSink = Rc::new(|_, _, _| {});
        let active_overlay = OverlayId::new(OVERLAY_ID);

        gpui_kit::AppContext::update_window(cx, win.into(), |_, window, cx| {
            let view = WorkspaceRenderView {
                window_id: pawsh_core::WindowId::new(),
                theme: &theme,
                motion: &motion,
                i18n: &i18n,
                system_tone: pawsh_core::ThemeTone::Dark,
                system_accent: None,
                terminal_settings: &pawsh_ui::TerminalSettings::default(),
                active_sessions_display: pawsh_ui::ActiveSessionsDisplay::TopTab,
                chrome_layout: pawsh_ui::ChromeLayoutState::default(),
                tabs: &[],
                active_tab: pawsh_core::TabId::new(),
                active_pane: None,
                active_session: None,
                active_cursor: None,
                active_env_style: None,
                all_sessions: &[],
                zoomed_pane: None,
                font_zoom_percent: None,
                window_focused: true,
                viewport_size: gpui_kit::size(gpui_kit::px(1200.0), gpui_kit::px(800.0)),
                active_overlay: Some(&active_overlay),
                active_popover: None,
                settings_open: false,
                active_settings_tab: None,
                active_settings_sub_section: None,
                settings_highlight_anchor: None,
                mcp_server_enabled: false,
                reduce_motion: true,
                commands: &cmds,
                quick_connect: &[],
                plugin_descriptors: &[],
                services: &services,
            };

            // Only active `split.right` + divider + search button render; disabled command stays in config.
            let slot_items = ui.render_titlebar_slot(TitlebarSlot::Right, &view, &sink);
            assert_eq!(slot_items.len(), 3);

            // Hiding the Search button keeps user-pinned commands and their divider visible.
            let hidden = vec![TITLEBAR_BTN_SEARCH.to_string()];
            let filtered_items =
                ui.render_titlebar_slot_filtered(TitlebarSlot::Right, &view, &hidden, &sink);
            assert_eq!(filtered_items.len(), 2);

            // Toggling pin emits SavePluginConfig + NotifyPluginUi WITHOUT CloseOverlay.
            let actions = ui.handle_message(
                Box::new(PaletteMsg::TogglePinCommand(CommandId::new("split.right"))),
                window,
                cx,
            );
            assert!(matches!(
                actions.as_slice(),
                [
                    HostAction::SavePluginConfig { .. },
                    HostAction::NotifyPluginUi
                ]
            ));

            // Re-pinning adds it back; disabled command was never erased.
            let actions_repin = ui.handle_message(
                Box::new(PaletteMsg::TogglePinCommand(CommandId::new("split.right"))),
                window,
                cx,
            );
            assert!(matches!(
                actions_repin.as_slice(),
                [
                    HostAction::SavePluginConfig { .. },
                    HostAction::NotifyPluginUi
                ]
            ));

            // Clearing all pinned commands via command ID emits SavePluginConfig.
            let clear_actions =
                ui.handle_command(&CommandId::new(CMD_CLEAR_PINNED), &view, window, cx);
            assert!(matches!(
                clear_actions.as_slice(),
                [
                    HostAction::SavePluginConfig { .. },
                    HostAction::NotifyPluginUi
                ]
            ));
            let after_clear = ui.render_titlebar_slot(TitlebarSlot::Right, &view, &sink);
            assert_eq!(after_clear.len(), 1);
        })
        .unwrap();
    }

    #[test]
    fn palette_virtual_layout_maps_grouped_items_to_exact_row_indices() {
        let mut reg = CommandRegistry::new();
        for i in 0..300_usize {
            let category = match i % 3 {
                0 => "Workspace",
                1 => "SSH",
                _ => "SFTP",
            };
            let mut spec = CommandSpec::new(
                format!("test.cmd.{i:03}"),
                "test.owner",
                format!("Command {i:03}"),
            );
            spec.category = category.to_string();
            spec.description = format!("Action {i}");
            reg.register(spec);
        }

        let items = build_palette_items_i18n("", &reg, &[], None);
        // 300 registered commands + 1 built-in "New Local Tab" entry.
        assert_eq!(items.len(), 301);

        let layout = modal::PaletteVirtualLayout::from_items(items);
        assert_eq!(layout.item_to_row.len(), 301);
        // Grouped items insert at least one category header row ahead of items.
        assert!(layout.rows.len() > 301);
        for (item_idx, &row_idx) in layout.item_to_row.iter().enumerate() {
            assert!(
                matches!(layout.rows.get(row_idx), Some(modal::PaletteVirtualRow::Item(i)) if *i == item_idx),
                "item_to_row[{item_idx}] -> {row_idx} must point to Item({item_idx})"
            );
        }
    }
}
