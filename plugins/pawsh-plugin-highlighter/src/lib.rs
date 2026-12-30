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
    CURRENT_BUILTIN_VERSION, CaptureGroupStyle, CompileError, CompiledRuleSet, HighlightRule,
    HighlighterConfig, HighlighterEngine, PatternInspection, PresetGroup, RegexCaptureGroupInfo,
    RuleKind, build_col_map, default_preset_rules, inspect_regex_capture_groups,
    inspect_rule_pattern, is_preset_group_active, preset_rules, toggle_preset_group,
    validate_rule_pattern,
};
pub use i18n::{BUNDLE_EN, BUNDLE_ZH_CN, HighlighterCmdKey, HighlighterKey, TRANSLATION_BUNDLES};

use gpui_kit::{AnyElement, App, Keystroke, Window};
use parking_lot::RwLock;
use pawsh_core::{PluginId, RgbColor, RowHighlighter, global_i18n};
use pawsh_plugin_api::{
    CommandId, CommandSpec, HookFlags, HostAction, PawshPlugin, PluginActivateContext,
    PluginCapabilities, PluginCategory, PluginDeactivateContext, PluginInitContext, PluginManifest,
    PluginResult, SettingsSearchItem, SettingsSubSectionDescriptor, SettingsTabDescriptor,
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
    GroupSelector,
    GroupFgHex,
    GroupBgHex,
}

impl EditField {
    fn next(self, has_selected_group: bool) -> Self {
        match self {
            Self::Name => Self::Pattern,
            Self::Pattern => Self::FgHex,
            Self::FgHex => Self::BgHex,
            Self::BgHex => {
                if has_selected_group {
                    Self::GroupSelector
                } else {
                    Self::Name
                }
            }
            Self::GroupSelector => Self::GroupFgHex,
            Self::GroupFgHex => Self::GroupBgHex,
            Self::GroupBgHex => Self::Name,
        }
    }

    fn prev(self, has_selected_group: bool) -> Self {
        match self {
            Self::Name => {
                if has_selected_group {
                    Self::GroupBgHex
                } else {
                    Self::BgHex
                }
            }
            Self::Pattern => Self::Name,
            Self::FgHex => Self::Pattern,
            Self::BgHex => Self::FgHex,
            Self::GroupSelector => Self::BgHex,
            Self::GroupFgHex => Self::GroupSelector,
            Self::GroupBgHex => Self::GroupFgHex,
        }
    }

    const fn is_group_field(self) -> bool {
        matches!(
            self,
            Self::GroupSelector | Self::GroupFgHex | Self::GroupBgHex
        )
    }
}

/// Ephemeral UI state owned by [`HighlighterUiPlugin`].
#[derive(Clone, Debug, Default)]
pub struct HighlighterUiState {
    pub selected_rule_id: Option<String>,
    pub selected_group_index: Option<usize>,
    pub focused_field: Option<EditField>,
    pub fg_hex_input: String,
    pub bg_hex_input: String,
    pub group_fg_hex_input: String,
    pub group_bg_hex_input: String,
    pub name_edit: TextEditState,
    pub pattern_edit: TextEditState,
    pub fg_hex_edit: TextEditState,
    pub bg_hex_edit: TextEditState,
    pub group_selector_edit: TextEditState,
    pub group_fg_hex_edit: TextEditState,
    pub group_bg_hex_edit: TextEditState,
}

impl HighlighterUiState {
    fn sync_from_rule(&mut self, rule: Option<&HighlightRule>) {
        self.selected_group_index = None;
        self.name_edit = TextEditState::new(rule.map_or_default(|r| r.name.clone()));
        self.pattern_edit = TextEditState::new(rule.map_or_default(|r| r.pattern.clone()));
        self.fg_hex_input = rule.and_then(|r| r.fg).map_or_default(RgbColor::to_hex);
        self.bg_hex_input = rule.and_then(|r| r.bg).map_or_default(RgbColor::to_hex);
        self.fg_hex_edit = TextEditState::new(self.fg_hex_input.clone());
        self.bg_hex_edit = TextEditState::new(self.bg_hex_input.clone());
        self.sync_from_group(None);
    }

    fn sync_from_group(&mut self, group: Option<&CaptureGroupStyle>) {
        self.group_selector_edit = TextEditState::new(group.map_or_default(|g| g.group.clone()));
        self.group_fg_hex_input = group.and_then(|g| g.fg).map_or_default(RgbColor::to_hex);
        self.group_bg_hex_input = group.and_then(|g| g.bg).map_or_default(RgbColor::to_hex);
        self.group_fg_hex_edit = TextEditState::new(self.group_fg_hex_input.clone());
        self.group_bg_hex_edit = TextEditState::new(self.group_bg_hex_input.clone());
    }

    pub fn edit_for(&self, field: EditField) -> &TextEditState {
        match field {
            EditField::Name => &self.name_edit,
            EditField::Pattern => &self.pattern_edit,
            EditField::FgHex => &self.fg_hex_edit,
            EditField::BgHex => &self.bg_hex_edit,
            EditField::GroupSelector => &self.group_selector_edit,
            EditField::GroupFgHex => &self.group_fg_hex_edit,
            EditField::GroupBgHex => &self.group_bg_hex_edit,
        }
    }

    pub fn edit_for_mut(&mut self, field: EditField) -> &mut TextEditState {
        match field {
            EditField::Name => &mut self.name_edit,
            EditField::Pattern => &mut self.pattern_edit,
            EditField::FgHex => &mut self.fg_hex_edit,
            EditField::BgHex => &mut self.bg_hex_edit,
            EditField::GroupSelector => &mut self.group_selector_edit,
            EditField::GroupFgHex => &mut self.group_fg_hex_edit,
            EditField::GroupBgHex => &mut self.group_bg_hex_edit,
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
    AddGroupStyle(String),
    RemoveGroupStyle {
        id: String,
        index: usize,
    },
    SelectGroupStyle(Option<usize>),
    SetGroupSelector {
        id: String,
        index: usize,
        group: String,
    },
    ToggleGroupBold {
        id: String,
        index: usize,
    },
    ToggleGroupItalic {
        id: String,
        index: usize,
    },
    ToggleGroupUnderline {
        id: String,
        index: usize,
    },
    SetGroupFg {
        id: String,
        index: usize,
        color: Option<RgbColor>,
    },
    SetGroupBg {
        id: String,
        index: usize,
        color: Option<RgbColor>,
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
                if field.is_some_and(EditField::is_group_field) && !self.has_active_selected_group()
                {
                    self.ui.focused_field = None;
                } else {
                    self.ui.focused_field = field;
                    if let (Some(rule_id), Some(f)) = (self.ui.selected_rule_id.clone(), field) {
                        self.sync_field_from_rule(&rule_id, f);
                    }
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
                if kind != RuleKind::Regex
                    && self.ui.selected_rule_id.as_deref() == Some(id.as_str())
                {
                    self.ui.selected_group_index = None;
                    self.ui.sync_from_group(None);
                    if self.ui.focused_field.is_some_and(EditField::is_group_field) {
                        self.ui.focused_field = None;
                    }
                }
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
            HighlighterMessage::AddGroupStyle(id) => {
                const GROUP_PALETTE: &[RgbColor] = &[
                    RgbColor::new(56, 189, 248),  // sky
                    RgbColor::new(74, 222, 128),  // green
                    RgbColor::new(251, 191, 36),  // amber
                    RgbColor::new(251, 146, 60),  // orange
                    RgbColor::new(167, 139, 250), // violet
                    RgbColor::new(34, 211, 238),  // cyan
                    RgbColor::new(244, 114, 182), // pink
                    RgbColor::new(248, 113, 113), // red
                ];
                let mut guard = self.shared.write();
                let Some(rule) = guard.config.rules.iter_mut().find(|r| r.id == id) else {
                    return Vec::new();
                };
                let existing: std::collections::HashSet<String> = rule
                    .group_styles
                    .iter()
                    .map(|g| g.group.trim().to_string())
                    .collect();
                let detected = inspect_regex_capture_groups(
                    &rule.pattern,
                    rule.case_insensitive,
                    rule.whole_word,
                );
                let default_selector = detected
                    .iter()
                    .map(RegexCaptureGroupInfo::selector)
                    .find(|sel| !existing.contains(sel))
                    .unwrap_or_else(|| {
                        let mut n = 1usize;
                        while existing.contains(&n.to_string()) {
                            n += 1;
                        }
                        n.to_string()
                    });
                let color = GROUP_PALETTE[rule.group_styles.len() % GROUP_PALETTE.len()];
                let new_group = CaptureGroupStyle::new(
                    default_selector,
                    Some(color),
                    None,
                    false,
                    false,
                    false,
                );
                let new_idx = rule.group_styles.len();
                rule.group_styles.push(new_group.clone());
                let cfg = guard.config.clone();
                drop(guard);
                self.ui.selected_group_index = Some(new_idx);
                self.ui.sync_from_group(Some(&new_group));
                self.ui.focused_field = Some(EditField::GroupSelector);
                self.persist_and_refresh(&cfg)
            }
            HighlighterMessage::RemoveGroupStyle { id, index } => {
                let mut guard = self.shared.write();
                let Some(rule) = guard.config.rules.iter_mut().find(|r| r.id == id) else {
                    return Vec::new();
                };
                if index >= rule.group_styles.len() {
                    return Vec::new();
                }
                rule.group_styles.remove(index);
                let next_selected = match self.ui.selected_group_index {
                    Some(sel) if sel == index => None,
                    Some(sel) if sel > index => Some(sel - 1),
                    other => other,
                };
                let synced_group = next_selected
                    .and_then(|i| rule.group_styles.get(i))
                    .cloned();
                let cfg = guard.config.clone();
                drop(guard);
                self.ui.selected_group_index = next_selected;
                if self.ui.focused_field.is_some_and(EditField::is_group_field) {
                    self.ui.focused_field = None;
                }
                self.ui.sync_from_group(synced_group.as_ref());
                self.persist_and_refresh(&cfg)
            }
            HighlighterMessage::SelectGroupStyle(index) => {
                self.ui.selected_group_index = index;
                if self.ui.focused_field.is_some_and(EditField::is_group_field) {
                    self.ui.focused_field = None;
                }
                let guard = self.shared.read();
                let group = self
                    .ui
                    .selected_rule_id
                    .as_deref()
                    .and_then(|sid| guard.config.rules.iter().find(|r| r.id == sid))
                    .and_then(|r| index.and_then(|i| r.group_styles.get(i)));
                self.ui.sync_from_group(group);
                vec![HostAction::NotifyPluginUi]
            }
            HighlighterMessage::SetGroupSelector { id, index, group } => {
                if self.ui.selected_group_index == Some(index) {
                    self.ui.group_selector_edit = TextEditState::new(group.clone());
                }
                self.mutate_group(&id, index, |g| g.group = group)
            }
            HighlighterMessage::ToggleGroupBold { id, index } => {
                self.mutate_group(&id, index, |g| g.bold = !g.bold)
            }
            HighlighterMessage::ToggleGroupItalic { id, index } => {
                self.mutate_group(&id, index, |g| g.italic = !g.italic)
            }
            HighlighterMessage::ToggleGroupUnderline { id, index } => {
                self.mutate_group(&id, index, |g| g.underline = !g.underline)
            }
            HighlighterMessage::SetGroupFg { id, index, color } => {
                if self.ui.selected_group_index == Some(index) {
                    let hex = color.map_or_default(RgbColor::to_hex);
                    self.ui.group_fg_hex_input.clone_from(&hex);
                    self.ui.group_fg_hex_edit = TextEditState::new(hex);
                }
                self.mutate_group(&id, index, |g| g.fg = color)
            }
            HighlighterMessage::SetGroupBg { id, index, color } => {
                if self.ui.selected_group_index == Some(index) {
                    let hex = color.map_or_default(RgbColor::to_hex);
                    self.ui.group_bg_hex_input.clone_from(&hex);
                    self.ui.group_bg_hex_edit = TextEditState::new(hex);
                }
                self.mutate_group(&id, index, |g| g.bg = color)
            }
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

    fn mutate_group(
        &self,
        id: &str,
        index: usize,
        f: impl FnOnce(&mut CaptureGroupStyle),
    ) -> Vec<HostAction> {
        let mut guard = self.shared.write();
        let Some(rule) = guard.config.rules.iter_mut().find(|r| r.id == id) else {
            return Vec::new();
        };
        let Some(group) = rule.group_styles.get_mut(index) else {
            return Vec::new();
        };
        f(group);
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
            EditField::GroupSelector => {
                let current = self.ui.selected_group_index.and_then(|idx| {
                    self.shared
                        .read()
                        .config
                        .rules
                        .iter()
                        .find(|r| r.id == rule_id)
                        .and_then(|r| r.group_styles.get(idx))
                        .map(|g| g.group.clone())
                });
                if let Some(sel) = current {
                    self.ui.group_selector_edit.sync_text(&sel);
                }
            }
            EditField::GroupFgHex => {
                self.ui
                    .group_fg_hex_edit
                    .sync_text(&self.ui.group_fg_hex_input);
            }
            EditField::GroupBgHex => {
                self.ui
                    .group_bg_hex_edit
                    .sync_text(&self.ui.group_bg_hex_input);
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
            EditField::GroupSelector => {
                let Some(index) = self.ui.selected_group_index else {
                    return vec![HostAction::NotifyPluginUi];
                };
                let text = self.ui.group_selector_edit.text().to_string();
                self.mutate_group(rule_id, index, |g| g.group = text)
            }
            EditField::GroupFgHex | EditField::GroupBgHex => {
                let Some(index) = self.ui.selected_group_index else {
                    return vec![HostAction::NotifyPluginUi];
                };
                clamp_hex_edit(self.ui.edit_for_mut(field));
                let raw = self.ui.edit_for(field).text().to_string();
                if field == EditField::GroupFgHex {
                    self.ui.group_fg_hex_input.clone_from(&raw);
                } else {
                    self.ui.group_bg_hex_input.clone_from(&raw);
                }
                if raw.trim().is_empty() {
                    return self.mutate_group(rule_id, index, |g| {
                        if field == EditField::GroupFgHex {
                            g.fg = None;
                        } else {
                            g.bg = None;
                        }
                    });
                }
                if let Ok(parsed) = RgbColor::from_hex(&raw) {
                    return self.mutate_group(rule_id, index, |g| {
                        if field == EditField::GroupFgHex {
                            g.fg = Some(parsed);
                        } else {
                            g.bg = Some(parsed);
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
            EditField::Name | EditField::Pattern | EditField::GroupSelector => {
                self.ui.edit_for_mut(field).insert_single_line(text)
            }
            EditField::FgHex | EditField::BgHex | EditField::GroupFgHex | EditField::GroupBgHex => {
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
                EditField::Name | EditField::Pattern | EditField::GroupSelector => {
                    edit.insert_single_line(text);
                }
                EditField::FgHex
                | EditField::BgHex
                | EditField::GroupFgHex
                | EditField::GroupBgHex => {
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
            && matches!(
                view.active_settings_sub_section,
                None | Some(settings_tab::SUB_RULES)
            )
            && view.active_overlay.is_none()
            && view.active_popover.is_none()
    }

    fn has_active_selected_group(&self) -> bool {
        let (Some(rule_id), Some(idx)) = (
            self.ui.selected_rule_id.as_deref(),
            self.ui.selected_group_index,
        ) else {
            return false;
        };
        self.shared
            .read()
            .config
            .rules
            .iter()
            .find(|r| r.id == rule_id)
            .is_some_and(|r| r.kind == RuleKind::Regex && idx < r.group_styles.len())
    }

    fn active_focused_field(&self) -> Option<EditField> {
        let field = self.ui.focused_field?;
        if field.is_group_field() && !self.has_active_selected_group() {
            return None;
        }
        Some(field)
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
        Self::tab_is_interactive(view) && self.active_focused_field().is_some()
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

    fn settings_tab_description(
        &self,
        tab_id: &str,
        _view: &WorkspaceRenderView<'_>,
    ) -> Option<String> {
        (tab_id == TAB_HIGHLIGHTER).then(|| HighlighterKey::PluginDescription.key().to_string())
    }

    fn settings_sub_sections(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Vec<SettingsSubSectionDescriptor> {
        if tab_id != TAB_HIGHLIGHTER {
            return Vec::new();
        }
        let guard = self.shared.read();
        if !guard.active {
            return Vec::new();
        }
        let config = guard.config.clone();
        drop(guard);
        settings_tab::build_sub_sections(&config, &self.engine, view)
    }

    fn render_settings_overview_header(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
        _sink: &HostActionSink,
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
        Some(settings_tab::render_highlighter_overview_header(
            &config,
            &self.engine,
            view,
        ))
    }

    fn render_settings_sub_section(
        &self,
        tab_id: &str,
        sub_section_id: &str,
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
        Some(settings_tab::render_highlighter_sub_section(
            sub_section_id,
            &config,
            &self.engine,
            &self.ui,
            view,
            sink,
        ))
    }

    fn clear_settings_input_focus(&mut self) {
        self.ui.focused_field = None;
    }

    fn settings_search_items(&self, _view: &WorkspaceRenderView<'_>) -> Vec<SettingsSearchItem> {
        let mut items = vec![
            SettingsSearchItem::new(TAB_HIGHLIGHTER, HighlighterKey::SectionPresets.key())
                .with_anchor(settings_tab::SUB_PRESETS)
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
                .with_anchor(settings_tab::SUB_RULES)
                .with_keywords([
                    HighlighterKey::ActionAddRule.key(),
                    HighlighterKey::FieldPattern.key(),
                    HighlighterKey::FieldFg.key(),
                    HighlighterKey::FieldBg.key(),
                    HighlighterKey::FieldPriority.key(),
                    HighlighterKey::FieldGroupStyles.key(),
                    "capture",
                    "group",
                    "section",
                ]),
        ];
        if let Some(st) = self.shared.try_read() {
            for rule in &st.config.rules {
                items.push(
                    SettingsSearchItem::new(TAB_HIGHLIGHTER, rule.name.clone())
                        .with_anchor(settings_tab::SUB_RULES)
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
        if !view.settings_open
            || view.active_settings_tab != Some(TAB_HIGHLIGHTER)
            || !matches!(
                view.active_settings_sub_section,
                None | Some(settings_tab::SUB_RULES)
            )
        {
            self.ui.focused_field = None;
            return None;
        }
        if view.active_overlay.is_some() || view.active_popover.is_some() {
            return None;
        }
        let Some(field) = self.active_focused_field() else {
            if self.ui.focused_field.is_some_and(EditField::is_group_field) {
                self.ui.focused_field = None;
            }
            return None;
        };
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
                    let has_group = self.has_active_selected_group();
                    let next = if keystroke.modifiers.shift {
                        field.prev(has_group)
                    } else {
                        field.next(has_group)
                    };
                    self.ui.focused_field = Some(next);
                    self.sync_field_from_rule(&rule_id, next);
                    return Some(vec![HostAction::NotifyPluginUi]);
                }
                _ => {}
            }
        }

        let outcome = match field {
            EditField::Name | EditField::Pattern | EditField::GroupSelector => self
                .ui
                .edit_for_mut(field)
                .handle_keystroke(keystroke, cx, false),
            EditField::FgHex | EditField::BgHex | EditField::GroupFgHex | EditField::GroupBgHex => {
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
                    && matches!(
                        field,
                        EditField::Name | EditField::Pattern | EditField::GroupSelector
                    )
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
        let field = self.active_focused_field()?;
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
        let field = self.active_focused_field()?;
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
        let field = self.active_focused_field()?;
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

    #[test]
    fn ui_capture_group_crud_editing_and_live_engine_refresh_work() {
        let shared = Arc::new(RwLock::new(SharedHighlighterState {
            active: true,
            config: HighlighterConfig::default(),
        }));
        let engine = Arc::new(HighlighterEngine::new(true, &default_preset_rules()));
        let mut ui = HighlighterUiPlugin {
            shared,
            engine: Arc::clone(&engine),
            ui: HighlighterUiState::default(),
        };

        // Add a custom regex rule with two named capture groups
        ui.apply_message(HighlighterMessage::AddRule);
        let rule_id = ui.ui.selected_rule_id.clone().unwrap();
        ui.apply_message(HighlighterMessage::SetRuleKind {
            id: rule_id.clone(),
            kind: RuleKind::Regex,
        });
        ui.apply_message(HighlighterMessage::ClearField(EditField::Pattern));
        ui.insert_text_into_field(EditField::Pattern, r"(?P<key>[a-z]+)=(?P<val>\d+)");
        ui.apply_message(HighlighterMessage::SetRuleFg {
            id: rule_id.clone(),
            color: None,
        });
        ui.apply_message(HighlighterMessage::ToggleRuleBold(rule_id.clone()));

        // Add first group: auto-detects `key`
        let rev_before = engine.revision();
        ui.apply_message(HighlighterMessage::AddGroupStyle(rule_id.clone()));
        assert!(engine.revision() > rev_before);
        assert_eq!(ui.ui.selected_group_index, Some(0));
        assert_eq!(ui.ui.group_selector_edit.text(), "key");

        // Add second group: auto-detects `val`
        ui.apply_message(HighlighterMessage::AddGroupStyle(rule_id.clone()));
        assert_eq!(ui.ui.selected_group_index, Some(1));
        assert_eq!(ui.ui.group_selector_edit.text(), "val");

        // Edit group 1 color via hex input and toggle bold/italic/underline
        ui.apply_message(HighlighterMessage::ClearField(EditField::GroupFgHex));
        ui.insert_text_into_field(EditField::GroupFgHex, "#4ADE80");
        ui.apply_message(HighlighterMessage::ToggleGroupBold {
            id: rule_id.clone(),
            index: 1,
        });
        ui.apply_message(HighlighterMessage::ToggleGroupItalic {
            id: rule_id.clone(),
            index: 1,
        });
        ui.apply_message(HighlighterMessage::ToggleGroupUnderline {
            id: rule_id.clone(),
            index: 1,
        });

        // Verify live engine immediately highlights both sections distinctly
        let mut spans = Vec::new();
        engine.highlight_row("retries=42", None, &mut spans);
        assert_eq!(spans.len(), 2);
        assert_eq!((spans[0].start_col, spans[0].end_col), (0, 7));
        assert_eq!((spans[1].start_col, spans[1].end_col), (8, 10));
        assert_eq!(spans[1].style.fg, Some(RgbColor::new(0x4A, 0xDE, 0x80)));
        assert!(spans[1].style.bold && spans[1].style.italic && spans[1].style.underline);

        // Select group 0, edit selector via SetGroupSelector, then remove group 0
        ui.apply_message(HighlighterMessage::SelectGroupStyle(Some(0)));
        assert_eq!(ui.ui.group_selector_edit.text(), "key");
        ui.apply_message(HighlighterMessage::SetGroupSelector {
            id: rule_id.clone(),
            index: 0,
            group: "1".to_string(),
        });
        assert_eq!(ui.ui.group_selector_edit.text(), "1");

        ui.apply_message(HighlighterMessage::RemoveGroupStyle {
            id: rule_id.clone(),
            index: 0,
        });
        assert_eq!(ui.ui.selected_group_index, None);
        let guard = ui.shared.read();
        let rule = guard.config.rules.iter().find(|r| r.id == rule_id).unwrap();
        assert_eq!(rule.group_styles.len(), 1);
        assert_eq!(rule.group_styles[0].group, "val");
    }

    #[test]
    fn switching_regex_to_keyword_clears_group_selection_and_hidden_focus() {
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

        // Select Unix Permissions (a Regex rule with built-in capture groups) and expand group 0
        let perm_id = "preset.perm.unix".to_string();
        ui.apply_message(HighlighterMessage::SelectRule(Some(perm_id.clone())));
        ui.apply_message(HighlighterMessage::SelectGroupStyle(Some(0)));
        ui.apply_message(HighlighterMessage::FocusField(Some(
            EditField::GroupSelector,
        )));
        assert_eq!(ui.ui.selected_group_index, Some(0));
        assert_eq!(ui.ui.focused_field, Some(EditField::GroupSelector));
        assert!(ui.has_active_selected_group());
        assert_eq!(ui.active_focused_field(), Some(EditField::GroupSelector));

        // Switching Regex -> Keyword clears group selection & hidden group focus (while preserving group_styles)
        ui.apply_message(HighlighterMessage::SetRuleKind {
            id: perm_id.clone(),
            kind: RuleKind::Keyword,
        });
        assert_eq!(ui.ui.selected_group_index, None);
        assert_eq!(ui.ui.focused_field, None);
        assert!(!ui.has_active_selected_group());
        assert_eq!(ui.active_focused_field(), None);

        // Focusing a group field while the rule is Keyword is rejected cleanly
        ui.apply_message(HighlighterMessage::FocusField(Some(EditField::GroupFgHex)));
        assert_eq!(ui.ui.focused_field, None);
        assert_eq!(ui.active_focused_field(), None);

        // Tab cycling from BgHex skips hidden group fields when rule is Keyword
        assert_eq!(
            EditField::BgHex.next(ui.has_active_selected_group()),
            EditField::Name
        );
        assert_eq!(
            EditField::Name.prev(ui.has_active_selected_group()),
            EditField::BgHex
        );

        // Switching back to Regex preserves stored group_styles and allows re-selecting them
        ui.apply_message(HighlighterMessage::SetRuleKind {
            id: perm_id.clone(),
            kind: RuleKind::Regex,
        });
        ui.apply_message(HighlighterMessage::SelectGroupStyle(Some(0)));
        ui.apply_message(HighlighterMessage::FocusField(Some(EditField::Pattern)));
        assert!(ui.has_active_selected_group());
        assert_eq!(ui.active_focused_field(), Some(EditField::Pattern));

        // Switching Regex -> Keyword again clears selected_group_index but preserves non-group focus (`Pattern`)
        ui.apply_message(HighlighterMessage::SetRuleKind {
            id: perm_id,
            kind: RuleKind::Keyword,
        });
        assert_eq!(ui.ui.selected_group_index, None);
        assert_eq!(ui.ui.focused_field, Some(EditField::Pattern));
        assert_eq!(ui.active_focused_field(), Some(EditField::Pattern));
    }

    #[test]
    fn highlighter_sub_menus_overview_search_anchors_and_focus_gating() {
        let shared = Arc::new(RwLock::new(SharedHighlighterState::default()));
        let engine = Arc::new(HighlighterEngine::default());
        let mut ui = HighlighterUiPlugin {
            shared,
            engine,
            ui: HighlighterUiState::default(),
        };
        {
            let mut guard = ui.shared.write();
            guard.active = true;
            guard.config = HighlighterConfig::default();
            ui.engine.update(guard.config.enabled, &guard.config.rules);
        }
        let first_rule_id = ui.shared.read().config.rules[0].id.clone();

        let theme = pawsh_ui::ResolvedTheme::core_default();
        let motion = pawsh_ui::MotionPolicy::instant();
        let i18n_reg = pawsh_core::I18nRegistry::with_core_bundles(Locale::En);
        i18n_reg.register_bundles(&PluginId::from(PLUGIN_ID), TRANSLATION_BUNDLES);
        let i18n = i18n_reg.snapshot();
        let term_settings = pawsh_ui::TerminalSettings::default();
        let commands = pawsh_plugin_api::CommandRegistry::new();
        let services = pawsh_plugin_api::ServiceRegistry::new();
        let sink = pawsh_ui::host_action_sink(|_, _, _| {});

        let make_view = |sub: Option<&'static str>| WorkspaceRenderView {
            window_id: pawsh_core::WindowId::new(),
            theme: &theme,
            motion: &motion,
            i18n: &i18n,
            system_tone: pawsh_core::ThemeTone::Dark,
            system_accent: None,
            terminal_settings: &term_settings,
            active_sessions_display: pawsh_ui::ActiveSessionsDisplay::default(),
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
            viewport_size: gpui_kit::size(gpui_kit::px(1024.0), gpui_kit::px(720.0)),
            active_overlay: None,
            active_popover: None,
            settings_open: true,
            active_settings_tab: Some(TAB_HIGHLIGHTER),
            active_settings_sub_section: sub,
            settings_highlight_anchor: None,
            mcp_server_enabled: false,
            reduce_motion: false,
            commands: &commands,
            quick_connect: &[],
            plugin_descriptors: &[],
            services: &services,
        };

        let overview = make_view(None);
        assert!(
            ui.settings_tab_description(TAB_HIGHLIGHTER, &overview)
                .is_some()
        );
        let subs = ui.settings_sub_sections(TAB_HIGHLIGHTER, &overview);
        let ids: Vec<&str> = subs.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, vec!["presets", "rules"]);
        assert!(
            ui.render_settings_overview_header(TAB_HIGHLIGHTER, &overview, &sink)
                .is_some()
        );
        assert!(
            ui.render_settings_tab(TAB_HIGHLIGHTER, &overview, &sink)
                .is_some()
        );
        for sub_id in &ids {
            assert!(
                ui.render_settings_sub_section(TAB_HIGHLIGHTER, sub_id, &overview, &sink)
                    .is_some()
            );
        }
        for item in ui.settings_search_items(&overview) {
            let anchor = item.anchor_id.as_deref().expect("search anchor set");
            assert!(ids.contains(&anchor), "unexpected anchor {anchor}");
        }

        ui.apply_message(HighlighterMessage::SelectRule(Some(first_rule_id)));
        ui.apply_message(HighlighterMessage::FocusField(Some(EditField::Pattern)));
        assert!(ui.wants_input(&make_view(Some(settings_tab::SUB_RULES))));
        assert!(!ui.wants_input(&make_view(Some(settings_tab::SUB_PRESETS))));
        assert!(ui.wants_input(&make_view(None)));

        ui.clear_settings_input_focus();
        assert!(!ui.wants_input(&make_view(None)));
        assert!(!ui.wants_input(&make_view(Some(settings_tab::SUB_RULES))));
    }
}
