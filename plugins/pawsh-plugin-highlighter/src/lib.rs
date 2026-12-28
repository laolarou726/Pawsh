//! Ultra-high-performance Custom Output Highlighting plugin (`pawsh.highlighter`) for Pawsh.
//!
//! Combines:
//! - Dual SIMD-accelerated `aho_corasick::AhoCorasick` keyword automata (case-sensitive &
//!   ASCII case-insensitive) with O(1) word-boundary filtering
//! - Single-pass `regex::RegexSet` prefilter gating targeted `regex::Regex` scans
//! - Lock-free `ArcSwap<CompiledRuleSet>` hot-swap + monotonic revision counter for 100%
//!   `TerminalCanvasCache` row reuse on unchanged rows
//! - Interactive `Output Highlighting` Preferences tab with presets, live preview, rule editor,
//!   and complete English (`en`) & Simplified Chinese (`zh-CN`) localization

pub mod engine;
pub mod i18n;
pub mod settings_tab;

pub use engine::{
    CURRENT_BUILTIN_VERSION, CompileError, CompiledRuleSet, HighlightRule, HighlighterConfig,
    HighlighterEngine, PresetGroup, RuleKind, build_col_map, default_preset_rules,
    is_preset_group_active, preset_rules, toggle_preset_group, validate_rule_pattern,
};
pub use i18n::{BUNDLE_EN, BUNDLE_ZH_CN, HighlighterCmdKey, HighlighterKey, TRANSLATION_BUNDLES};

use gpui_kit::{AnyElement, App, Keystroke, Window};
use parking_lot::RwLock;
use pawsh_core::{PluginId, RgbColor, RowHighlighter, global_i18n};
use pawsh_plugin_api::{
    CommandId, CommandSpec, HookFlags, HostAction, PawshPlugin, PluginActivateContext,
    PluginCapabilities, PluginCategory, PluginDeactivateContext, PluginInitContext, PluginManifest,
    PluginResult, SettingsSearchItem, SettingsTabDescriptor,
};
use pawsh_ui::components::{TextEditOutcome, TextEditState};
use pawsh_ui::{HostActionSink, IconName, UiPlugin, WorkspaceRenderView};
use std::any::Any;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// Canonical plugin identifier for Pawsh's Custom Output Highlighting plugin.
pub const PLUGIN_ID: &str = "pawsh.highlighter";

/// Settings tab slug contributed to Core's Preferences drawer.
pub const TAB_HIGHLIGHTER: &str = "highlighter";

/// Command ID toggling master output highlighting on/off.
pub const CMD_TOGGLE_HIGHLIGHTER: &str = "pawsh.highlighter.toggle";

/// Command ID opening Preferences directly on the Output Highlighting tab.
pub const CMD_OPEN_SETTINGS: &str = "pawsh.highlighter.open_settings";

static NEXT_RULE_SEQ: AtomicU64 = AtomicU64::new(1);

fn plugin_capabilities() -> PluginCapabilities {
    PluginCapabilities::ROW_HIGHLIGHTER
        | PluginCapabilities::SETTINGS_UI
        | PluginCapabilities::COMMANDS
        | PluginCapabilities::CONFIG_STORAGE
}

/// Shared state synchronized between [`HighlighterPlugin`] and [`HighlighterUiPlugin`].
#[derive(Debug, Default)]
struct SharedHighlighterState {
    active: bool,
    config: HighlighterConfig,
}

/// Editable text field focus inside the `Output Highlighting` settings tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditField {
    Name,
    Pattern,
    FgHex,
    BgHex,
}

impl EditField {
    fn next(self) -> Self {
        match self {
            Self::Name => Self::Pattern,
            Self::Pattern => Self::FgHex,
            Self::FgHex => Self::BgHex,
            Self::BgHex => Self::Name,
        }
    }

    fn prev(self) -> Self {
        match self {
            Self::Name => Self::BgHex,
            Self::Pattern => Self::Name,
            Self::FgHex => Self::Pattern,
            Self::BgHex => Self::FgHex,
        }
    }
}

/// Ephemeral UI state owned by [`HighlighterUiPlugin`].
#[derive(Clone, Debug, Default)]
pub struct HighlighterUiState {
    pub selected_rule_id: Option<String>,
    pub focused_field: Option<EditField>,
    pub fg_hex_input: String,
    pub bg_hex_input: String,
    pub name_edit: TextEditState,
    pub pattern_edit: TextEditState,
    pub fg_hex_edit: TextEditState,
    pub bg_hex_edit: TextEditState,
}

impl HighlighterUiState {
    fn sync_from_rule(&mut self, rule: Option<&HighlightRule>) {
        self.name_edit = TextEditState::new(rule.map_or_default(|r| r.name.clone()));
        self.pattern_edit = TextEditState::new(rule.map_or_default(|r| r.pattern.clone()));
        self.fg_hex_input = rule.and_then(|r| r.fg).map_or_default(RgbColor::to_hex);
        self.bg_hex_input = rule.and_then(|r| r.bg).map_or_default(RgbColor::to_hex);
        self.fg_hex_edit = TextEditState::new(self.fg_hex_input.clone());
        self.bg_hex_edit = TextEditState::new(self.bg_hex_input.clone());
    }

    pub fn edit_for(&self, field: EditField) -> &TextEditState {
        match field {
            EditField::Name => &self.name_edit,
            EditField::Pattern => &self.pattern_edit,
            EditField::FgHex => &self.fg_hex_edit,
            EditField::BgHex => &self.bg_hex_edit,
        }
    }

    pub fn edit_for_mut(&mut self, field: EditField) -> &mut TextEditState {
        match field {
            EditField::Name => &mut self.name_edit,
            EditField::Pattern => &mut self.pattern_edit,
            EditField::FgHex => &mut self.fg_hex_edit,
            EditField::BgHex => &mut self.bg_hex_edit,
        }
    }
}

fn is_hex_input_char(ch: char) -> bool {
    ch == '#' || ch.is_ascii_hexdigit()
}

fn clamp_hex_edit(edit: &mut TextEditState) {
    if edit.len() > 7 {
        let cursor = edit.cursor().min(7);
        let anchor = edit.selection_anchor().map(|a| a.min(7));
        let truncated = edit.text()[..7].to_string();
        edit.set_text(truncated);
        edit.set_selection(anchor, cursor);
    }
}

/// Internal UI mutations routed via [`HostAction::PluginMessage`].
#[derive(Clone, Debug)]
pub enum HighlighterMessage {
    SetMasterEnabled(bool),
    TogglePreset(PresetGroup),
    ResetDefaults,
    AddRule,
    DeleteRule(String),
    SelectRule(Option<String>),
    FocusField(Option<EditField>),
    SetFieldSelection {
        field: EditField,
        anchor: Option<usize>,
        cursor: usize,
    },
    ClearField(EditField),
    ToggleRuleEnabled(String),
    SetRuleKind {
        id: String,
        kind: RuleKind,
    },
    ToggleRuleCaseInsensitive(String),
    ToggleRuleWholeWord(String),
    ToggleRuleBold(String),
    ToggleRuleItalic(String),
    ToggleRuleUnderline(String),
    SetRuleFg {
        id: String,
        color: Option<RgbColor>,
    },
    SetRuleBg {
        id: String,
        color: Option<RgbColor>,
    },
    SetRulePriority {
        id: String,
        priority: u16,
    },
    AdjustRulePriority {
        id: String,
        delta: i32,
    },
}

/// Creates a paired `(Box<dyn PawshPlugin>, Box<dyn UiPlugin>)` for `pawsh.highlighter`
/// backed by a shared lock-free [`HighlighterEngine`].
pub fn create_plugin() -> (Box<dyn PawshPlugin>, Box<dyn UiPlugin>) {
    let shared = Arc::new(RwLock::new(SharedHighlighterState::default()));
    let engine = Arc::new(HighlighterEngine::default());
    (
        Box::new(HighlighterPlugin {
            shared: Arc::clone(&shared),
            engine: Arc::clone(&engine),
        }),
        Box::new(HighlighterUiPlugin {
            shared,
            engine,
            ui: HighlighterUiState::default(),
        }),
    )
}

/// Zero-UI lifecycle plugin owning manifest, i18n bundles, commands, and rule compilation.
pub struct HighlighterPlugin {
    shared: Arc<RwLock<SharedHighlighterState>>,
    engine: Arc<HighlighterEngine>,
}

impl PawshPlugin for HighlighterPlugin {
    fn manifest(&self) -> PluginManifest {
        PluginManifest {
            id: PluginId::from(PLUGIN_ID),
            name: "Output Highlighting",
            version: env!("CARGO_PKG_VERSION"),
            description: "High-performance keyword and regex output highlighting with Aho-Corasick and RegexSet.",
            author: "Pawsh",
            category: PluginCategory::Appearance,
            capabilities: plugin_capabilities(),
            optional_dependencies: &[],
            enabled_by_default: true,
        }
    }

    fn init(&mut self, ctx: &mut PluginInitContext<'_>) -> PluginResult<()> {
        ctx.register_translations(TRANSLATION_BUNDLES);
        Ok(())
    }

    fn activate(&mut self, ctx: &mut PluginActivateContext<'_>) -> PluginResult<()> {
        let cfg = HighlighterConfig::from_toml(ctx.raw_config());
        self.engine.update(cfg.enabled, &cfg.rules);
        {
            let mut guard = self.shared.write();
            guard.active = true;
            guard.config = cfg;
        }
        ctx.register_command(
            CommandSpec::new(
                CMD_TOGGLE_HIGHLIGHTER,
                PLUGIN_ID,
                "Toggle Output Highlighting",
            )
            .with_description("Enable or disable custom terminal output highlighting rules")
            .with_category("Appearance")
            .with_icon(IconName::Highlighter.asset_path()),
        )?;
        ctx.register_command(
            CommandSpec::new(
                CMD_OPEN_SETTINGS,
                PLUGIN_ID,
                "Open Output Highlighting Settings",
            )
            .with_description("Configure keyword and regex highlighting rules and colors")
            .with_category("Appearance")
            .with_icon(IconName::Highlighter.asset_path()),
        )?;
        ctx.logger().debug("output highlighter activated");
        Ok(())
    }

    fn deactivate(&mut self, _ctx: &mut PluginDeactivateContext) -> PluginResult<()> {
        self.shared.write().active = false;
        self.engine.disable();
        Ok(())
    }

    fn on_config_changed(&mut self, config: &toml::Value) {
        let parsed = HighlighterConfig::from_toml(Some(config));
        let mut guard = self.shared.write();
        if guard.config == parsed {
            return;
        }
        guard.config = parsed;
        if guard.active {
            self.engine
                .update(guard.config.enabled, &guard.config.rules);
        }
    }
}

/// GPUI 0.3 UI companion plugin providing [`RowHighlighter`] and the Settings tab.
pub struct HighlighterUiPlugin {
    shared: Arc<RwLock<SharedHighlighterState>>,
    engine: Arc<HighlighterEngine>,
    ui: HighlighterUiState,
}

impl HighlighterUiPlugin {
    fn persist_and_refresh(&self, cfg: &HighlighterConfig) -> Vec<HostAction> {
        self.engine.update(cfg.enabled, &cfg.rules);
        vec![
            HostAction::SavePluginConfig {
                plugin_id: PluginId::from(PLUGIN_ID),
                config: cfg.to_toml(),
            },
            HostAction::RefreshHighlighter,
            HostAction::NotifyPluginUi,
        ]
    }

    fn apply_message(&mut self, msg: HighlighterMessage) -> Vec<HostAction> {
        match msg {
            HighlighterMessage::SelectRule(id) => {
                self.ui.selected_rule_id = id;
                self.ui.focused_field = None;
                let guard = self.shared.read();
                let selected = self
                    .ui
                    .selected_rule_id
                    .as_deref()
                    .and_then(|sid| guard.config.rules.iter().find(|r| r.id == sid));
                self.ui.sync_from_rule(selected);
                vec![HostAction::NotifyPluginUi]
            }
            HighlighterMessage::FocusField(field) => {
                self.ui.focused_field = field;
                if let (Some(rule_id), Some(f)) = (self.ui.selected_rule_id.clone(), field) {
                    self.sync_field_from_rule(&rule_id, f);
                }
                vec![HostAction::NotifyPluginUi]
            }
            HighlighterMessage::SetFieldSelection {
                field,
                anchor,
                cursor,
            } => {
                self.ui.focused_field = Some(field);
                if let Some(rule_id) = self.ui.selected_rule_id.clone() {
                    self.sync_field_from_rule(&rule_id, field);
                }
                self.ui.edit_for_mut(field).set_selection(anchor, cursor);
                vec![HostAction::NotifyPluginUi]
            }
            HighlighterMessage::ClearField(field) => {
                self.ui.focused_field = Some(field);
                self.ui.edit_for_mut(field).clear();
                if let Some(rule_id) = self.ui.selected_rule_id.clone() {
                    self.commit_edit_field(&rule_id, field)
                } else {
                    vec![HostAction::NotifyPluginUi]
                }
            }
            HighlighterMessage::SetMasterEnabled(enabled) => {
                let mut guard = self.shared.write();
                guard.config.enabled = enabled;
                let cfg = guard.config.clone();
                drop(guard);
                self.persist_and_refresh(&cfg)
            }
            HighlighterMessage::TogglePreset(group) => {
                let mut guard = self.shared.write();
                toggle_preset_group(&mut guard.config.rules, group);
                let cfg = guard.config.clone();
                drop(guard);
                self.persist_and_refresh(&cfg)
            }
            HighlighterMessage::ResetDefaults => {
                let mut guard = self.shared.write();
                guard.config = HighlighterConfig::default();
                let cfg = guard.config.clone();
                drop(guard);
                self.ui.selected_rule_id = None;
                self.ui.focused_field = None;
                self.ui.sync_from_rule(None);
                self.persist_and_refresh(&cfg)
            }
            HighlighterMessage::AddRule => {
                let seq = NEXT_RULE_SEQ.fetch_add(1, Ordering::Relaxed);
                let new_id = format!("custom.rule.{seq}");
                let rule = HighlightRule {
                    id: new_id.clone(),
                    name: global_i18n()
                        .snapshot()
                        .msg(HighlighterKey::RuleNewName)
                        .into_owned(),
                    pattern: "TODO".to_string(),
                    ..HighlightRule::default()
                };
                self.ui.sync_from_rule(Some(&rule));
                self.ui.selected_rule_id = Some(new_id);
                self.ui.focused_field = Some(EditField::Pattern);
                let mut guard = self.shared.write();
                guard.config.rules.push(rule);
                let cfg = guard.config.clone();
                drop(guard);
                self.persist_and_refresh(&cfg)
            }
            HighlighterMessage::DeleteRule(id) => {
                let mut guard = self.shared.write();
                guard.config.rules.retain(|r| r.id != id);
                let cfg = guard.config.clone();
                drop(guard);
                if self.ui.selected_rule_id.as_deref() == Some(id.as_str()) {
                    self.ui.selected_rule_id = None;
                    self.ui.focused_field = None;
                    self.ui.sync_from_rule(None);
                }
                self.persist_and_refresh(&cfg)
            }
            HighlighterMessage::ToggleRuleEnabled(id) => {
                self.mutate_rule(&id, |r| r.enabled = !r.enabled)
            }
            HighlighterMessage::SetRuleKind { id, kind } => {
                self.mutate_rule(&id, |r| r.kind = kind)
            }
            HighlighterMessage::ToggleRuleCaseInsensitive(id) => {
                self.mutate_rule(&id, |r| r.case_insensitive = !r.case_insensitive)
            }
            HighlighterMessage::ToggleRuleWholeWord(id) => {
                self.mutate_rule(&id, |r| r.whole_word = !r.whole_word)
            }
            HighlighterMessage::ToggleRuleBold(id) => self.mutate_rule(&id, |r| r.bold = !r.bold),
            HighlighterMessage::ToggleRuleItalic(id) => {
                self.mutate_rule(&id, |r| r.italic = !r.italic)
            }
            HighlighterMessage::ToggleRuleUnderline(id) => {
                self.mutate_rule(&id, |r| r.underline = !r.underline)
            }
            HighlighterMessage::SetRuleFg { id, color } => {
                let hex = color.map_or_default(RgbColor::to_hex);
                self.ui.fg_hex_input.clone_from(&hex);
                self.ui.fg_hex_edit = TextEditState::new(hex);
                self.mutate_rule(&id, |r| r.fg = color)
            }
            HighlighterMessage::SetRuleBg { id, color } => {
                let hex = color.map_or_default(RgbColor::to_hex);
                self.ui.bg_hex_input.clone_from(&hex);
                self.ui.bg_hex_edit = TextEditState::new(hex);
                self.mutate_rule(&id, |r| r.bg = color)
            }
            HighlighterMessage::SetRulePriority { id, priority } => {
                self.mutate_rule(&id, |r| r.priority = priority)
            }
            HighlighterMessage::AdjustRulePriority { id, delta } => self.mutate_rule(&id, |r| {
                let next = i32::from(r.priority).saturating_add(delta).clamp(0, 999);
                r.priority = u16::try_from(next).unwrap_or(0);
            }),
        }
    }

    fn mutate_rule(&self, id: &str, f: impl FnOnce(&mut HighlightRule)) -> Vec<HostAction> {
        let mut guard = self.shared.write();
        let Some(rule) = guard.config.rules.iter_mut().find(|r| r.id == id) else {
            return Vec::new();
        };
        f(rule);
        let cfg = guard.config.clone();
        drop(guard);
        self.persist_and_refresh(&cfg)
    }

    fn sync_field_from_rule(&mut self, rule_id: &str, field: EditField) {
        match field {
            EditField::Name => {
                let current = self
                    .shared
                    .read()
                    .config
                    .rules
                    .iter()
                    .find(|r| r.id == rule_id)
                    .map(|r| r.name.clone());
                if let Some(name) = current {
                    self.ui.name_edit.sync_text(&name);
                }
            }
            EditField::Pattern => {
                let current = self
                    .shared
                    .read()
                    .config
                    .rules
                    .iter()
                    .find(|r| r.id == rule_id)
                    .map(|r| r.pattern.clone());
                if let Some(pattern) = current {
                    self.ui.pattern_edit.sync_text(&pattern);
                }
            }
            EditField::FgHex => {
                self.ui.fg_hex_edit.sync_text(&self.ui.fg_hex_input);
            }
            EditField::BgHex => {
                self.ui.bg_hex_edit.sync_text(&self.ui.bg_hex_input);
            }
        }
    }

    fn commit_edit_field(&mut self, rule_id: &str, field: EditField) -> Vec<HostAction> {
        match field {
            EditField::Name => {
                let text = self.ui.name_edit.text().to_string();
                self.mutate_rule(rule_id, |r| r.name = text)
            }
            EditField::Pattern => {
                let text = self.ui.pattern_edit.text().to_string();
                self.mutate_rule(rule_id, |r| r.pattern = text)
            }
            EditField::FgHex | EditField::BgHex => {
                clamp_hex_edit(self.ui.edit_for_mut(field));
                let raw = self.ui.edit_for(field).text().to_string();
                if field == EditField::FgHex {
                    self.ui.fg_hex_input.clone_from(&raw);
                } else {
                    self.ui.bg_hex_input.clone_from(&raw);
                }
                if raw.trim().is_empty() {
                    return self.mutate_rule(rule_id, |r| {
                        if field == EditField::FgHex {
                            r.fg = None;
                        } else {
                            r.bg = None;
                        }
                    });
                }
                if let Ok(parsed) = RgbColor::from_hex(&raw) {
                    return self.mutate_rule(rule_id, |r| {
                        if field == EditField::FgHex {
                            r.fg = Some(parsed);
                        } else {
                            r.bg = Some(parsed);
                        }
                    });
                }
                vec![HostAction::NotifyPluginUi]
            }
        }
    }

    fn insert_text_into_field(&mut self, field: EditField, text: &str) -> Option<Vec<HostAction>> {
        let rule_id = self.ui.selected_rule_id.clone()?;
        self.sync_field_from_rule(&rule_id, field);
        let changed = match field {
            EditField::Name | EditField::Pattern => {
                self.ui.edit_for_mut(field).insert_single_line(text)
            }
            EditField::FgHex | EditField::BgHex => {
                let edit = self.ui.edit_for_mut(field);
                let inserted = edit.insert_filtered(text, is_hex_input_char);
                clamp_hex_edit(edit);
                inserted
            }
        };
        if !changed {
            return None;
        }
        Some(self.commit_edit_field(&rule_id, field))
    }

    #[cfg(test)]
    fn apply_text_edit(
        &mut self,
        field: EditField,
        insert: Option<&str>,
        backspace: bool,
    ) -> Vec<HostAction> {
        let Some(rule_id) = self.ui.selected_rule_id.clone() else {
            return Vec::new();
        };
        self.sync_field_from_rule(&rule_id, field);
        let edit = self.ui.edit_for_mut(field);
        if backspace {
            edit.backspace();
        } else if let Some(text) = insert {
            match field {
                EditField::Name | EditField::Pattern => {
                    edit.insert_single_line(text);
                }
                EditField::FgHex | EditField::BgHex => {
                    edit.insert_filtered(text, is_hex_input_char);
                    clamp_hex_edit(edit);
                }
            }
        }
        self.commit_edit_field(&rule_id, field)
    }

    fn tab_is_interactive(view: &WorkspaceRenderView<'_>) -> bool {
        view.settings_open
            && view.active_settings_tab == Some(TAB_HIGHLIGHTER)
            && view.active_overlay.is_none()
            && view.active_popover.is_none()
    }
}

impl UiPlugin for HighlighterUiPlugin {
    fn id(&self) -> PluginId {
        PluginId::from(PLUGIN_ID)
    }

    fn capabilities(&self) -> PluginCapabilities {
        plugin_capabilities()
    }

    fn priority(&self) -> i32 {
        60
    }

    fn subscribed_events(&self) -> HookFlags {
        HookFlags::empty()
    }

    fn wants_input(&self, view: &WorkspaceRenderView<'_>) -> bool {
        Self::tab_is_interactive(view) && self.ui.focused_field.is_some()
    }

    fn on_activate(
        &mut self,
        config: Option<&toml::Value>,
        _config_root: &Path,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        let mut guard = self.shared.write();
        if !guard.active {
            guard.config = HighlighterConfig::from_toml(config);
            guard.active = true;
            self.engine
                .update(guard.config.enabled, &guard.config.rules);
        }
        vec![HostAction::RefreshHighlighter]
    }

    fn on_deactivate(&mut self, _window: &mut Window, _cx: &mut App) -> Vec<HostAction> {
        self.shared.write().active = false;
        self.engine.disable();
        self.ui.focused_field = None;
        vec![HostAction::RefreshHighlighter]
    }

    fn provide_row_highlighter(&self) -> Option<Arc<dyn RowHighlighter>> {
        if !self.shared.read().active {
            return None;
        }
        Some(Arc::clone(&self.engine) as Arc<dyn RowHighlighter>)
    }

    fn settings_tabs(&self) -> Vec<SettingsTabDescriptor> {
        vec![SettingsTabDescriptor {
            id: TAB_HIGHLIGHTER.to_string(),
            owner: PluginId::from(PLUGIN_ID),
            label: HighlighterKey::TabTitle.key().to_string(),
            icon_path: Some(IconName::Highlighter.asset_path().to_string()),
            priority: 45,
        }]
    }

    fn settings_search_items(&self, _view: &WorkspaceRenderView<'_>) -> Vec<SettingsSearchItem> {
        let mut items = vec![
            SettingsSearchItem::new(TAB_HIGHLIGHTER, HighlighterKey::SectionPresets.key())
                .with_keywords([
                    HighlighterKey::PresetLogLevels.key(),
                    HighlighterKey::PresetHttpStatus.key(),
                    HighlighterKey::PresetNetworkIds.key(),
                    HighlighterKey::PresetDatesTimes.key(),
                    HighlighterKey::PresetFilePermissions.key(),
                    HighlighterKey::PresetGitDiff.key(),
                    "regex",
                    "highlight",
                    "log",
                    "error",
                    "ip",
                    "ipv4",
                    "ipv6",
                    "date",
                    "timestamp",
                    "permission",
                    "mode",
                ]),
            SettingsSearchItem::new(TAB_HIGHLIGHTER, HighlighterKey::SectionRules.key())
                .with_keywords([
                    HighlighterKey::ActionAddRule.key(),
                    HighlighterKey::FieldPattern.key(),
                    HighlighterKey::FieldFg.key(),
                    HighlighterKey::FieldBg.key(),
                    HighlighterKey::FieldPriority.key(),
                ]),
        ];
        if let Some(st) = self.shared.try_read() {
            for rule in &st.config.rules {
                items.push(
                    SettingsSearchItem::new(TAB_HIGHLIGHTER, rule.name.clone())
                        .with_section(HighlighterKey::SectionRules.key())
                        .with_keyword(rule.pattern.clone()),
                );
            }
        }
        items
    }

    fn render_settings_tab(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if tab_id != TAB_HIGHLIGHTER {
            return None;
        }
        let guard = self.shared.read();
        if !guard.active {
            return None;
        }
        let config = guard.config.clone();
        drop(guard);
        Some(settings_tab::render_highlighter_tab(
            &config,
            &self.engine,
            &self.ui,
            view,
            sink,
        ))
    }

    fn handle_message(
        &mut self,
        msg: Box<dyn Any>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        let Ok(hl_msg) = msg.downcast::<HighlighterMessage>() else {
            return Vec::new();
        };
        self.apply_message(*hl_msg)
    }

    fn handle_command(
        &mut self,
        command_id: &CommandId,
        _view: &WorkspaceRenderView<'_>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        match command_id.as_str() {
            CMD_TOGGLE_HIGHLIGHTER => {
                let next_enabled = !self.shared.read().config.enabled;
                self.apply_message(HighlighterMessage::SetMasterEnabled(next_enabled))
            }
            CMD_OPEN_SETTINGS => vec![HostAction::OpenSettingsTab(TAB_HIGHLIGHTER.to_string())],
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
        if !view.settings_open || view.active_settings_tab != Some(TAB_HIGHLIGHTER) {
            self.ui.focused_field = None;
            return None;
        }
        if view.active_overlay.is_some() || view.active_popover.is_some() {
            return None;
        }
        let field = self.ui.focused_field?;
        let rule_id = self.ui.selected_rule_id.clone()?;
        self.sync_field_from_rule(&rule_id, field);

        let has_cmd = keystroke.modifiers.control || keystroke.modifiers.platform;
        if !has_cmd && !keystroke.modifiers.alt && !keystroke.modifiers.function {
            match keystroke.key.as_str() {
                "escape" | "enter" => {
                    self.ui.focused_field = None;
                    return Some(vec![HostAction::NotifyPluginUi]);
                }
                "tab" => {
                    let next = if keystroke.modifiers.shift {
                        field.prev()
                    } else {
                        field.next()
                    };
                    self.ui.focused_field = Some(next);
                    self.sync_field_from_rule(&rule_id, next);
                    return Some(vec![HostAction::NotifyPluginUi]);
                }
                _ => {}
            }
        }

        let outcome = match field {
            EditField::Name | EditField::Pattern => self
                .ui
                .edit_for_mut(field)
                .handle_keystroke(keystroke, cx, false),
            EditField::FgHex | EditField::BgHex => {
                let edit = self.ui.edit_for_mut(field);
                let out =
                    edit.handle_keystroke_with_filter(keystroke, cx, false, is_hex_input_char);
                if out == TextEditOutcome::TextChanged {
                    clamp_hex_edit(edit);
                }
                out
            }
        };

        match outcome {
            TextEditOutcome::TextChanged => Some(self.commit_edit_field(&rule_id, field)),
            TextEditOutcome::SelectionChanged => Some(vec![HostAction::NotifyPluginUi]),
            TextEditOutcome::Ignored => {
                if !has_cmd
                    && !keystroke.modifiers.alt
                    && !keystroke.modifiers.function
                    && keystroke.key == "space"
                    && matches!(field, EditField::Name | EditField::Pattern)
                    && self.ui.edit_for_mut(field).insert_str(" ")
                {
                    return Some(self.commit_edit_field(&rule_id, field));
                }
                None
            }
        }
    }

    fn handle_copy(&self, view: &WorkspaceRenderView<'_>) -> Option<String> {
        if !Self::tab_is_interactive(view) {
            return None;
        }
        let field = self.ui.focused_field?;
        self.ui.edit_for(field).copy_text(false)
    }

    fn handle_paste(
        &mut self,
        text: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Option<Vec<HostAction>> {
        if !Self::tab_is_interactive(view) {
            return None;
        }
        let field = self.ui.focused_field?;
        self.insert_text_into_field(field, text)
    }

    fn handle_text_input(
        &mut self,
        text: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Option<Vec<HostAction>> {
        if !Self::tab_is_interactive(view) {
            return None;
        }
        let field = self.ui.focused_field?;
        self.insert_text_into_field(field, text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_config::PluginsConfig;
    use pawsh_core::Locale;
    use pawsh_plugin_api::PluginHost;
    use std::collections::HashSet;
    use std::path::PathBuf;

    #[test]
    fn plugin_registers_i18n_commands_and_toggles_highlighter_lifecycle() {
        let (domain, ui) = create_plugin();
        let mut host = PluginHost::new();
        let id = host.register(domain).unwrap();
        assert_eq!(id.as_str(), PLUGIN_ID);

        // Translations registered in init() work in both English and Chinese
        assert_eq!(host.i18n().t("highlighter.tab.title"), "Highlighting");
        host.i18n().set_locale(Locale::ZhCn);
        assert_eq!(host.i18n().t("highlighter.tab.title"), "输出高亮");

        // Inactive before activate()
        assert!(ui.provide_row_highlighter().is_none());

        let cfg = PluginsConfig::default();
        host.activate_plugin(&id, &cfg, &PathBuf::from("/tmp"))
            .unwrap();
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_TOGGLE_HIGHLIGHTER))
                .is_some()
        );
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_OPEN_SETTINGS))
                .is_some()
        );

        let hl = ui
            .provide_row_highlighter()
            .expect("active plugin provides RowHighlighter");
        assert!(hl.is_enabled());
        let mut spans = Vec::new();
        hl.highlight_row("ERROR: upstream 502", None, &mut spans);
        assert_eq!(spans.len(), 2);

        // Deactivating purges commands, translations, and disables highlighter cleanly
        host.deactivate_plugin(&id).unwrap();
        assert!(ui.provide_row_highlighter().is_none());
        assert!(!hl.is_enabled());
    }

    #[test]
    fn en_and_zh_cn_translation_bundles_have_exact_key_parity() {
        let en_entries = BUNDLE_EN.collect_entries();
        let zh_entries = BUNDLE_ZH_CN.collect_entries();
        let en_keys: HashSet<&str> = en_entries.iter().map(|(k, _)| k.as_str()).collect();
        let zh_keys: HashSet<&str> = zh_entries.iter().map(|(k, _)| k.as_str()).collect();

        assert_eq!(en_keys.len(), en_entries.len(), "duplicate EN key");
        assert_eq!(zh_keys.len(), zh_entries.len(), "duplicate ZH-CN key");
        assert_eq!(en_keys, zh_keys, "EN and ZH-CN key sets must match 1:1");

        for (k, v) in &en_entries {
            assert!(!v.trim().is_empty(), "empty EN value for {k}");
        }
        for (k, v) in &zh_entries {
            assert!(!v.trim().is_empty(), "empty ZH-CN value for {k}");
        }
    }

    #[test]
    fn ui_plugin_messages_update_rules_and_emit_refresh_and_save_actions() {
        let (domain, ui_box) = create_plugin();
        let mut host = PluginHost::new();
        let id = host.register(domain).unwrap();
        let cfg = PluginsConfig::default();
        host.activate_plugin(&id, &cfg, &PathBuf::from("/tmp"))
            .unwrap();

        let hl = ui_box.provide_row_highlighter().unwrap();
        assert!(hl.revision() >= 2);

        let shared = Arc::new(RwLock::new(SharedHighlighterState {
            active: true,
            config: HighlighterConfig::default(),
        }));
        let engine = Arc::new(HighlighterEngine::new(true, &default_preset_rules()));
        let rev_before = engine.revision();
        let mut ui = HighlighterUiPlugin {
            shared,
            engine: Arc::clone(&engine),
            ui: HighlighterUiState::default(),
        };
        let actions = ui.apply_message(HighlighterMessage::AddRule);
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, HostAction::SavePluginConfig { .. }))
        );
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, HostAction::RefreshHighlighter))
        );
        assert!(engine.revision() > rev_before);
        assert_eq!(ui.ui.focused_field, Some(EditField::Pattern));

        // Edit pattern, name, fg hex, bg hex, and priority via UI text/message helpers
        let added_id = ui.ui.selected_rule_id.clone().unwrap();
        ui.apply_text_edit(EditField::Pattern, Some("_NOW"), false);
        ui.apply_text_edit(EditField::Pattern, None, true);
        ui.apply_text_edit(EditField::FgHex, None, true);
        ui.ui.fg_hex_input.clear();
        ui.apply_text_edit(EditField::FgHex, Some("#22D3EE"), false);
        ui.ui.bg_hex_input.clear();
        ui.apply_text_edit(EditField::BgHex, Some("#1E293B"), false);
        ui.apply_message(HighlighterMessage::AdjustRulePriority {
            id: added_id.clone(),
            delta: -100,
        });

        let guard = ui.shared.read();
        let edited = guard
            .config
            .rules
            .iter()
            .find(|r| r.id == added_id)
            .unwrap();
        assert_eq!(edited.pattern, "TODO_NO");
        assert_eq!(edited.fg, Some(RgbColor::new(0x22, 0xD3, 0xEE)));
        assert_eq!(edited.bg, Some(RgbColor::new(0x1E, 0x29, 0x3B)));
        assert_eq!(edited.priority, 0);
        drop(guard);

        // Delete rule cleanly clears selection
        ui.apply_message(HighlighterMessage::DeleteRule(added_id));
        assert!(ui.ui.selected_rule_id.is_none());
        assert!(ui.ui.focused_field.is_none());
    }

    #[test]
    fn text_edit_selection_copy_clear_and_hex_clamp_work() {
        let shared = Arc::new(RwLock::new(SharedHighlighterState {
            active: true,
            config: HighlighterConfig::default(),
        }));
        let engine = Arc::new(HighlighterEngine::new(true, &default_preset_rules()));
        let mut ui = HighlighterUiPlugin {
            shared,
            engine,
            ui: HighlighterUiState::default(),
        };
        ui.apply_message(HighlighterMessage::AddRule);
        let added_id = ui.ui.selected_rule_id.clone().unwrap();

        // Select "TO" in "TODO" and replace via insert_text_into_field (IME/paste)
        ui.apply_message(HighlighterMessage::SetFieldSelection {
            field: EditField::Pattern,
            anchor: Some(0),
            cursor: 2,
        });
        assert_eq!(
            ui.ui
                .edit_for(EditField::Pattern)
                .copy_text(false)
                .as_deref(),
            Some("TO")
        );
        ui.insert_text_into_field(EditField::Pattern, "FIXME_");
        {
            let guard = ui.shared.read();
            let rule = guard
                .config
                .rules
                .iter()
                .find(|r| r.id == added_id)
                .unwrap();
            assert_eq!(rule.pattern, "FIXME_DO");
        }

        // Hex input filters non-hex chars and clamps to 7 chars
        ui.apply_message(HighlighterMessage::ClearField(EditField::FgHex));
        ui.insert_text_into_field(EditField::FgHex, "#11GG223344");
        assert_eq!(ui.ui.fg_hex_input, "#112233");
        {
            let guard = ui.shared.read();
            let rule = guard
                .config
                .rules
                .iter()
                .find(|r| r.id == added_id)
                .unwrap();
            assert_eq!(rule.fg, Some(RgbColor::new(0x11, 0x22, 0x33)));
        }

        // ClearField clears Name cleanly
        ui.apply_message(HighlighterMessage::ClearField(EditField::Name));
        {
            let guard = ui.shared.read();
            let rule = guard
                .config
                .rules
                .iter()
                .find(|r| r.id == added_id)
                .unwrap();
            assert_eq!(rule.name, "");
        }
    }
}
