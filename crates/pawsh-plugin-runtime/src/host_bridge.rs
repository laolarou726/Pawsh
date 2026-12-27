//! Bridges connecting [`ExternalPluginHost`] into `pawsh-plugin-api` (`RowHighlighter`,
//! `QuickConnectProvider`, `PawshPlugin`, `CommandSpec`, `HostEvent`, and `HookFlags`).

use crate::api::{
    ExternalCommandRegistration, ExternalHighlightRule, ExternalKeybindingRegistration,
};
use crate::host::ExternalPluginHost;
use crate::manifest::ValidatedExternalManifest;
use aho_corasick::{AhoCorasick, AhoCorasickBuilder};
use arc_swap::ArcSwap;
use parking_lot::Mutex;
use pawsh_core::{HighlightSpan, HighlightStyle, PluginId, RowHighlighter, SessionTarget};
use pawsh_plugin_api::{
    CommandSpec, HookFlags, HostAction, HostEvent, KeybindingSpec, PawshPlugin,
    PluginActivateContext, PluginCapabilities, PluginCategory, PluginDeactivateContext,
    PluginManifest, PluginResult, QuickConnectEntry, QuickConnectProvider,
};
use regex::{Regex, RegexBuilder, RegexSet, RegexSetBuilder};
use std::collections::HashSet;
use std::sync::{Arc, OnceLock};

/// Deduplicated `&'static str` interner used only when bridging dynamic external manifests
/// into `PluginManifest` / `KeybindingSpec` static string slices so repeated reloads never
/// leak unbounded memory.
pub(crate) fn intern_static_str(s: &str) -> &'static str {
    static POOL: OnceLock<Mutex<HashSet<&'static str>>> = OnceLock::new();
    let pool = POOL.get_or_init(|| Mutex::new(HashSet::new()));
    let mut guard = pool.lock();
    if let Some(&existing) = guard.get(s) {
        return existing;
    }
    let leaked: &'static str = Box::leak(s.to_owned().into_boxed_str());
    guard.insert(leaked);
    leaked
}

/// Compiled lock-free highlight rule set merged across all active external plugins.
#[derive(Default)]
struct CompiledExternalRules {
    revision: u64,
    literal_cs: Option<AhoCorasick>,
    literal_cs_styles: Vec<(HighlightStyle, u16)>,
    literal_ci: Option<AhoCorasick>,
    literal_ci_styles: Vec<(HighlightStyle, u16)>,
    regex_set: Option<RegexSet>,
    regexes: Vec<(Regex, HighlightStyle, u16)>,
}

impl CompiledExternalRules {
    fn compile(revision: u64, rules: &[ExternalHighlightRule]) -> Self {
        let mut cs_pats = Vec::new();
        let mut cs_styles = Vec::new();
        let mut ci_pats = Vec::new();
        let mut ci_styles = Vec::new();
        let mut rx_pats = Vec::new();
        let mut rx_compiled = Vec::new();

        for rule in rules {
            let style = HighlightStyle {
                fg: rule.fg,
                bg: rule.bg,
                bold: rule.bold,
                italic: rule.italic,
                underline: rule.underline,
            };
            if style.is_empty() || rule.pattern.is_empty() {
                continue;
            }
            if rule.is_regex {
                let pat = if rule.case_insensitive {
                    format!("(?i){}", rule.pattern)
                } else {
                    rule.pattern.clone()
                };
                if let Ok(re) = RegexBuilder::new(&pat).size_limit(256 * 1024).build() {
                    rx_pats.push(pat);
                    rx_compiled.push((re, style, rule.priority));
                }
            } else if rule.case_insensitive {
                ci_pats.push(rule.pattern.as_str());
                ci_styles.push((style, rule.priority));
            } else {
                cs_pats.push(rule.pattern.as_str());
                cs_styles.push((style, rule.priority));
            }
        }

        let literal_cs = (!cs_pats.is_empty())
            .then(|| AhoCorasick::new(&cs_pats).ok())
            .flatten();
        let literal_ci = (!ci_pats.is_empty())
            .then(|| {
                AhoCorasickBuilder::new()
                    .ascii_case_insensitive(true)
                    .build(&ci_pats)
                    .ok()
            })
            .flatten();
        let regex_set = (!rx_pats.is_empty())
            .then(|| {
                RegexSetBuilder::new(&rx_pats)
                    .size_limit(512 * 1024)
                    .build()
                    .ok()
            })
            .flatten();

        Self {
            revision,
            literal_cs,
            literal_cs_styles: cs_styles,
            literal_ci,
            literal_ci_styles: ci_styles,
            regex_set,
            regexes: rx_compiled,
        }
    }

    fn is_enabled(&self) -> bool {
        self.literal_cs.is_some() || self.literal_ci.is_some() || self.regex_set.is_some()
    }
}

/// Lock-free [`RowHighlighter`] dynamically fed by active external plugins' `add_highlight_rule`
/// registrations.
pub struct ExternalRowHighlighter {
    compiled: ArcSwap<CompiledExternalRules>,
}

impl Default for ExternalRowHighlighter {
    fn default() -> Self {
        Self::new()
    }
}

impl ExternalRowHighlighter {
    pub fn new() -> Self {
        Self {
            compiled: ArcSwap::from_pointee(CompiledExternalRules::default()),
        }
    }

    pub(crate) fn update(&self, revision: u64, rules: &[ExternalHighlightRule]) {
        self.compiled
            .store(Arc::new(CompiledExternalRules::compile(revision, rules)));
    }
}

impl RowHighlighter for ExternalRowHighlighter {
    fn revision(&self) -> u64 {
        self.compiled.load().revision
    }

    fn is_enabled(&self) -> bool {
        self.compiled.load().is_enabled()
    }

    fn highlight_row(&self, row_text: &str, col_map: Option<&[u16]>, out: &mut Vec<HighlightSpan>) {
        let rules = self.compiled.load();
        if !rules.is_enabled() || row_text.is_empty() {
            return;
        }
        let byte_to_col = |byte_idx: usize| -> u16 {
            if let Some(map) = col_map {
                map.get(byte_idx)
                    .copied()
                    .unwrap_or_else(|| map.last().copied().unwrap_or(0).saturating_add(1))
            } else {
                u16::try_from(byte_idx).unwrap_or(u16::MAX)
            }
        };

        if let Some(ref ac) = rules.literal_cs {
            for m in ac.find_iter(row_text) {
                let (style, priority) = rules.literal_cs_styles[m.pattern().as_usize()];
                out.push(HighlightSpan::new(
                    byte_to_col(m.start()),
                    byte_to_col(m.end()),
                    style,
                    priority,
                ));
            }
        }
        if let Some(ref ac) = rules.literal_ci {
            for m in ac.find_iter(row_text) {
                let (style, priority) = rules.literal_ci_styles[m.pattern().as_usize()];
                out.push(HighlightSpan::new(
                    byte_to_col(m.start()),
                    byte_to_col(m.end()),
                    style,
                    priority,
                ));
            }
        }
        if let Some(ref rset) = rules.regex_set {
            for idx in rset.matches(row_text) {
                let (ref re, style, priority) = rules.regexes[idx];
                for m in re.find_iter(row_text) {
                    if m.start() < m.end() {
                        out.push(HighlightSpan::new(
                            byte_to_col(m.start()),
                            byte_to_col(m.end()),
                            style,
                            priority,
                        ));
                    }
                }
            }
        }
    }
}

/// [`QuickConnectProvider`] exposing quick-connect entries registered by active external plugins.
pub struct ExternalQuickConnectProvider {
    pub(crate) host: ExternalPluginHost,
}

impl QuickConnectProvider for ExternalQuickConnectProvider {
    fn provider_id(&self) -> &'static str {
        "pawsh.external_runtime"
    }

    fn provider_meta(&self) -> pawsh_plugin_api::ConnectionProviderMeta {
        let mut schemes: Vec<String> = self
            .host
            .quick_connect_items()
            .into_iter()
            .map(|item| item.transport_id)
            .collect();
        schemes.sort();
        schemes.dedup();
        pawsh_plugin_api::ConnectionProviderMeta {
            provider_id: self.provider_id().to_string(),
            display_name: "External".to_string(),
            short_name: "External".to_string(),
            icon_path: Some("icons/blocks.svg".to_string()),
            transport_schemes: schemes,
            primary_create_command: None,
            refresh_command: None,
            priority: 90,
            show_when_empty_in_filter: false,
        }
    }

    fn parse_direct_target(&self, _query: &str) -> Option<QuickConnectEntry> {
        None
    }

    fn search_entries(&self, query: &str) -> Vec<QuickConnectEntry> {
        let q = query.trim().to_ascii_lowercase();
        self.host
            .quick_connect_items()
            .into_iter()
            .filter(|item| {
                q.is_empty()
                    || item.title.to_ascii_lowercase().contains(&q)
                    || item.subtitle.to_ascii_lowercase().contains(&q)
                    || item.id.to_ascii_lowercase().contains(&q)
            })
            .map(|item| QuickConnectEntry {
                id: format!("{}:{}", item.owner, item.id),
                provider_id: self.provider_id().to_string(),
                title: item.title.clone(),
                subtitle: item.subtitle.clone(),
                badge: item.badge.clone(),
                icon_path: Some("icons/blocks.svg".to_string()),
                color_tag: None,
                favorite: false,
                is_direct: false,
                target: SessionTarget {
                    transport_id: item.transport_id,
                    label: item.title,
                    subtitle: (!item.subtitle.is_empty()).then_some(item.subtitle),
                    icon_path: Some("icons/blocks.svg".to_string()),
                    color_tag: None,
                    env_tag: None,
                    payload: item.payload,
                },
                edit_command: None,
                delete_command: None,
            })
            .collect()
    }
}

const ALL_EXTERNAL_SESSION_HOOKS: HookFlags = HookFlags::ON_SESSION_OPENED
    .union(HookFlags::ON_SESSION_CLOSED)
    .union(HookFlags::ON_TITLE_CHANGED)
    .union(HookFlags::ON_BELL)
    .union(HookFlags::ON_CWD_CHANGED)
    .union(HookFlags::ON_COMMAND_FINISHED);

pub(crate) fn external_event_name_to_hook_bits(event_name: &str) -> HookFlags {
    match event_name {
        "session_opened" => HookFlags::ON_SESSION_OPENED,
        "session_closed" => HookFlags::ON_SESSION_CLOSED,
        "session_title_changed" => HookFlags::ON_TITLE_CHANGED,
        "session_bell" => HookFlags::ON_BELL,
        "cwd_changed" => HookFlags::ON_CWD_CHANGED,
        "command_finished" => HookFlags::ON_COMMAND_FINISHED,
        "session_focused" | "*" => ALL_EXTERNAL_SESSION_HOOKS,
        _ => HookFlags::empty(),
    }
}

pub(crate) fn host_event_to_hook_bit(event: &HostEvent) -> HookFlags {
    match event {
        HostEvent::SessionOpened { .. } => HookFlags::ON_SESSION_OPENED,
        HostEvent::SessionClosed { .. } => HookFlags::ON_SESSION_CLOSED,
        HostEvent::SessionTitleChanged { .. } => HookFlags::ON_TITLE_CHANGED,
        HostEvent::SessionBell { .. } => HookFlags::ON_BELL,
        HostEvent::CwdChanged { .. } => HookFlags::ON_CWD_CHANGED,
        HostEvent::CommandFinished { .. } => HookFlags::ON_COMMAND_FINISHED,
        _ => HookFlags::empty(),
    }
}

pub(crate) fn build_command_specs(
    owner: &PluginId,
    commands: &[ExternalCommandRegistration],
    keybindings: &[ExternalKeybindingRegistration],
) -> Vec<CommandSpec> {
    commands
        .iter()
        .map(|cmd| {
            let mut spec = CommandSpec::new(cmd.id.clone(), owner.clone(), cmd.title.clone())
                .with_description(cmd.description.clone())
                .with_category(cmd.category.clone());
            if let Some(ref icon) = cmd.icon_path {
                spec = spec.with_icon(icon.clone());
            }
            for kb in keybindings.iter().filter(|k| k.command_id == cmd.id) {
                let binding = KeybindingSpec {
                    macos: kb.macos.as_deref().map(intern_static_str),
                    other: kb.other.as_deref().map(intern_static_str),
                    context: kb.context.as_deref().map(intern_static_str),
                };
                spec = spec.with_keybinding(binding);
            }
            spec
        })
        .collect()
}

pub(crate) fn serialize_host_event(event: &HostEvent) -> Option<(&'static str, serde_json::Value)> {
    match event {
        HostEvent::SessionOpened { session_id, target } => Some((
            "session_opened",
            serde_json::json!({
                "event": "session_opened",
                "session_id": session_id.to_string(),
                "transport_id": target.transport_id,
                "label": target.label,
            }),
        )),
        HostEvent::SessionClosed { session_id } => Some((
            "session_closed",
            serde_json::json!({
                "event": "session_closed",
                "session_id": session_id.to_string(),
            }),
        )),
        HostEvent::SessionTitleChanged { session_id, title } => Some((
            "session_title_changed",
            serde_json::json!({
                "event": "session_title_changed",
                "session_id": session_id.to_string(),
                "title": title,
            }),
        )),
        HostEvent::SessionBell { session_id } => Some((
            "session_bell",
            serde_json::json!({
                "event": "session_bell",
                "session_id": session_id.to_string(),
            }),
        )),
        HostEvent::CwdChanged { session_id, cwd } => Some((
            "cwd_changed",
            serde_json::json!({
                "event": "cwd_changed",
                "session_id": session_id.to_string(),
                "cwd": cwd,
            }),
        )),
        HostEvent::CommandFinished {
            session_id,
            command,
            exit_code,
            duration_ms,
            cwd,
            ..
        } => Some((
            "command_finished",
            serde_json::json!({
                "event": "command_finished",
                "session_id": session_id.to_string(),
                "command": command,
                "exit_code": exit_code,
                "duration_ms": duration_ms,
                "cwd": cwd,
            }),
        )),
        _ => None,
    }
}

/// Host-level [`PawshPlugin`] bridge (`"pawsh.external_runtime"`) integrating [`ExternalPluginHost`]
/// into Core's [`pawsh_plugin_api::PluginHost`].
pub struct ExternalPluginBridgePlugin {
    pub(crate) host: ExternalPluginHost,
}

impl PawshPlugin for ExternalPluginBridgePlugin {
    fn manifest(&self) -> PluginManifest {
        PluginManifest {
            id: PluginId::from("pawsh.external_runtime"),
            name: "External Plugin Runtime",
            version: env!("CARGO_PKG_VERSION"),
            description: "Sandboxed pure-Rust wasmi WASM and Lua third-party plugin ecosystem with capabilities, Ed25519 signing, and live hot reload",
            author: "Pawsh",
            category: PluginCategory::Utility,
            capabilities: PluginCapabilities::COMMANDS
                | PluginCapabilities::KEYBINDINGS
                | PluginCapabilities::QUICK_CONNECT
                | PluginCapabilities::STATUS_BAR_UI
                | PluginCapabilities::SIDEBAR_UI
                | PluginCapabilities::ROW_HIGHLIGHTER
                | PluginCapabilities::SESSION_HOOKS
                | PluginCapabilities::SETTINGS_UI
                | PluginCapabilities::NETWORK_IO
                | PluginCapabilities::FILESYSTEM_READ
                | PluginCapabilities::SERVICES,
            optional_dependencies: &[],
            enabled_by_default: true,
        }
    }

    fn activate(&mut self, ctx: &mut PluginActivateContext<'_>) -> PluginResult<()> {
        self.host.attach_i18n(Arc::clone(ctx.i18n()));
        let _ = self.host.load_all();
        ctx.register_service(Arc::new(self.host.clone()))?;
        ctx.register_quick_connect(self.host.quick_connect_provider())?;
        for spec in self.host.command_specs() {
            ctx.register_command(spec)?;
        }
        ctx.subscribe_hooks(
            HookFlags::ON_SESSION_OPENED
                | HookFlags::ON_SESSION_CLOSED
                | HookFlags::ON_TITLE_CHANGED
                | HookFlags::ON_BELL
                | HookFlags::ON_CWD_CHANGED
                | HookFlags::ON_COMMAND_FINISHED,
        )?;
        Ok(())
    }

    fn deactivate(&mut self, _ctx: &mut PluginDeactivateContext) -> PluginResult<()> {
        self.host.unload_all_plugins();
        Ok(())
    }

    fn on_host_event(&mut self, event: &HostEvent) -> Vec<HostAction> {
        self.host.dispatch_host_event(event)
    }
}

pub(crate) struct SingleExternalPluginAdapter {
    pub(crate) host: ExternalPluginHost,
    pub(crate) manifest: ValidatedExternalManifest,
}

impl PawshPlugin for SingleExternalPluginAdapter {
    fn manifest(&self) -> PluginManifest {
        PluginManifest {
            id: self.manifest.id.clone(),
            name: intern_static_str(&self.manifest.name),
            version: intern_static_str(&self.manifest.version),
            description: intern_static_str(&self.manifest.description),
            author: intern_static_str(&self.manifest.author),
            category: self.manifest.category,
            capabilities: self.manifest.capabilities,
            optional_dependencies: &[],
            enabled_by_default: self.manifest.enabled_by_default,
        }
    }

    fn activate(&mut self, ctx: &mut PluginActivateContext<'_>) -> PluginResult<()> {
        if let Some(contribs) = self.host.contributions_of(&self.manifest.id) {
            if self
                .manifest
                .capabilities
                .contains(PluginCapabilities::COMMANDS)
            {
                for spec in build_command_specs(
                    &self.manifest.id,
                    &contribs.commands,
                    &contribs.keybindings,
                ) {
                    ctx.register_command(spec)?;
                }
            }
            if self
                .manifest
                .capabilities
                .contains(PluginCapabilities::SESSION_HOOKS)
                && !contribs.session_hooks.is_empty()
            {
                ctx.subscribe_hooks(
                    HookFlags::ON_SESSION_OPENED
                        | HookFlags::ON_SESSION_CLOSED
                        | HookFlags::ON_TITLE_CHANGED
                        | HookFlags::ON_BELL
                        | HookFlags::ON_CWD_CHANGED
                        | HookFlags::ON_COMMAND_FINISHED,
                )?;
            }
        }
        Ok(())
    }

    fn on_host_event(&mut self, event: &HostEvent) -> Vec<HostAction> {
        self.host.dispatch_host_event(event)
    }
}
