//! Dynamic, zero-coupling keyboard shortcuts catalog builder for `pawsh.shortcuts_hud`.
//!
//! Discovers all shortcuts strictly from the active [`CommandRegistry`] (so disabling any plugin
//! removes its shortcuts instantaneously) plus live [`TerminalSettings`] clipboard shortcuts
//! (`smart_ctrl_c`, `ctrl_v_paste`), parses both GPUI [`KeybindingSpec`] chords and human-readable
//! shortcut hints into uniform platform keycaps, collapses `core.profile.0..8`, and supports
//! localized multi-token search filtering.

use crate::i18n::ShortcutsHudKey;
use pawsh_config::{KeybindingConflict, KeybindingsConfig, TerminalSettings};
use pawsh_core::I18nSnapshot;
use pawsh_plugin_api::{CommandId, CommandRegistry, CommandSpec};
use pawsh_ui::IconName;
use std::borrow::Cow;
use std::collections::HashMap;

/// Ordered logical categories displayed as cards inside the Shortcuts Quick Reference HUD.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ShortcutCategory {
    Tabs,
    SplitPanes,
    TerminalClipboard,
    SearchNavigation,
    SshRemote,
    AppearanceTools,
}

impl ShortcutCategory {
    /// Display order of category cards.
    pub const ALL: [Self; 6] = [
        Self::Tabs,
        Self::SplitPanes,
        Self::TerminalClipboard,
        Self::SearchNavigation,
        Self::SshRemote,
        Self::AppearanceTools,
    ];

    pub const fn key(self) -> ShortcutsHudKey {
        match self {
            Self::Tabs => ShortcutsHudKey::CategoryTabs,
            Self::SplitPanes => ShortcutsHudKey::CategorySplitPanes,
            Self::TerminalClipboard => ShortcutsHudKey::CategoryTerminalClipboard,
            Self::SearchNavigation => ShortcutsHudKey::CategorySearchNavigation,
            Self::SshRemote => ShortcutsHudKey::CategorySshRemote,
            Self::AppearanceTools => ShortcutsHudKey::CategoryAppearanceTools,
        }
    }

    pub const fn i18n_key(self) -> &'static str {
        self.key().key()
    }

    pub const fn icon(self) -> IconName {
        match self {
            Self::Tabs => IconName::PanelTop,
            Self::SplitPanes => IconName::SplitHorizontal,
            Self::TerminalClipboard => IconName::Terminal,
            Self::SearchNavigation => IconName::Search,
            Self::SshRemote => IconName::Server,
            Self::AppearanceTools => IconName::Palette,
        }
    }

    const fn index(self) -> usize {
        match self {
            Self::Tabs => 0,
            Self::SplitPanes => 1,
            Self::TerminalClipboard => 2,
            Self::SearchNavigation => 3,
            Self::SshRemote => 4,
            Self::AppearanceTools => 5,
        }
    }
}

/// Single shortcut row displayed inside a category card in the HUD.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShortcutEntry {
    /// Active command invoked when clicking this row in `Pinned` mode (`None` for informational
    /// collapsed/synthetic rows such as `Open Local Profile 1–9` or `Smart Ctrl+C`).
    pub command_id: Option<CommandId>,
    pub title: String,
    pub description: String,
    pub keycaps: Vec<String>,
    pub category: ShortcutCategory,
    pub icon_path: Option<String>,
    /// `true` when the user overrode or unbound this shortcut in `[keybindings]`.
    pub is_customized: bool,
    /// `true` when explicitly unbound (`KeybindingOverride::Unbound`).
    pub is_unbound: bool,
    /// `true` when this shortcut collides with another active command on this platform.
    pub has_conflict: bool,
}

/// Builds grouped, filtered shortcut entries from active workspace commands and terminal settings.
pub fn build_shortcuts_catalog(
    commands: &CommandRegistry,
    terminal_settings: &TerminalSettings,
    i18n: &I18nSnapshot,
    show_unbound: bool,
    query: &str,
) -> Vec<(ShortcutCategory, Vec<ShortcutEntry>)> {
    build_shortcuts_catalog_with_overrides(
        commands,
        terminal_settings,
        None,
        &[],
        i18n,
        show_unbound,
        query,
    )
}

/// Builds grouped, filtered shortcut entries honoring live user `[keybindings]` overrides and
/// active conflict warnings.
pub fn build_shortcuts_catalog_with_overrides(
    commands: &CommandRegistry,
    terminal_settings: &TerminalSettings,
    overrides: Option<&KeybindingsConfig>,
    conflicts: &[KeybindingConflict],
    i18n: &I18nSnapshot,
    show_unbound: bool,
    query: &str,
) -> Vec<(ShortcutCategory, Vec<ShortcutEntry>)> {
    build_shortcuts_catalog_for_platform_with_overrides(
        commands,
        terminal_settings,
        overrides,
        conflicts,
        i18n,
        show_unbound,
        query,
        cfg!(target_os = "macos"),
    )
}

/// Platform-parameterized catalog builder (enables deterministic cross-platform unit tests).
pub fn build_shortcuts_catalog_for_platform(
    commands: &CommandRegistry,
    terminal_settings: &TerminalSettings,
    i18n: &I18nSnapshot,
    show_unbound: bool,
    query: &str,
    is_macos: bool,
) -> Vec<(ShortcutCategory, Vec<ShortcutEntry>)> {
    build_shortcuts_catalog_for_platform_with_overrides(
        commands,
        terminal_settings,
        None,
        &[],
        i18n,
        show_unbound,
        query,
        is_macos,
    )
}

/// Platform-parameterized catalog builder honoring live `[keybindings]` overrides and conflicts.
#[allow(
    clippy::too_many_arguments,
    reason = "catalog builder takes command registry, settings, keybinding overrides/conflicts, i18n, filter flags, and platform flag"
)]
pub fn build_shortcuts_catalog_for_platform_with_overrides(
    commands: &CommandRegistry,
    terminal_settings: &TerminalSettings,
    overrides: Option<&KeybindingsConfig>,
    conflicts: &[KeybindingConflict],
    i18n: &I18nSnapshot,
    show_unbound: bool,
    query: &str,
    is_macos: bool,
) -> Vec<(ShortcutCategory, Vec<ShortcutEntry>)> {
    let mut conflict_actions: HashMap<&str, bool> = HashMap::new();
    for conflict in conflicts {
        conflict_actions.insert(conflict.first_action_id.as_str(), true);
        conflict_actions.insert(conflict.second_action_id.as_str(), true);
    }

    let mut buckets: [Vec<ShortcutEntry>; 6] = std::array::from_fn(|_| Vec::new());
    let mut saw_profile_shortcut = false;

    for spec in commands.all() {
        let id_str = spec.id.as_str();

        // Collapse dynamic `core.profile.0..8` entries into one concise "Open Local Profile 1–9" row.
        if let Some(rest) = id_str.strip_prefix("core.profile.") {
            if rest.parse::<usize>().is_ok_and(|idx| idx < 9)
                && (spec.shortcut_hint_macos.is_some() || spec.shortcut_hint_other.is_some())
            {
                saw_profile_shortcut = true;
            }
            continue;
        }

        let default_keycaps = extract_spec_keycaps(spec, is_macos);
        let (keycaps, is_customized, is_unbound) =
            if let Some(ov) = overrides.and_then(|cfg| cfg.get(id_str)) {
                if ov.is_unbound() {
                    (Vec::new(), true, true)
                } else {
                    let first_override = ov
                        .chords()
                        .into_iter()
                        .next()
                        .map_or_default(|c| parse_keybinding_chord(c, is_macos));
                    let customized = first_override != default_keycaps;
                    (first_override, customized, false)
                }
            } else {
                (default_keycaps, false, false)
            };

        if keycaps.is_empty() && !show_unbound && !is_unbound {
            continue;
        }
        if is_unbound && !show_unbound {
            continue;
        }

        let category = classify_command(spec);
        let title = localized_command_title(spec, i18n).into_owned();
        let description = localized_command_description(spec, i18n).into_owned();

        let command_id = (id_str != "core.select_tab_1_9").then(|| spec.id.clone());
        let has_conflict = conflict_actions.contains_key(id_str);
        buckets[category.index()].push(ShortcutEntry {
            command_id,
            title,
            description,
            keycaps,
            category,
            icon_path: spec.icon_path.clone(),
            is_customized,
            is_unbound,
            has_conflict,
        });
    }

    if saw_profile_shortcut {
        let profile_keys = if is_macos {
            vec!["⌘".to_string(), "⌥".to_string(), "1–9".to_string()]
        } else {
            vec!["Ctrl".to_string(), "Shift".to_string(), "1–9".to_string()]
        };
        buckets[ShortcutCategory::Tabs.index()].push(ShortcutEntry {
            command_id: None,
            title: i18n.msg(ShortcutsHudKey::EntryProfiles19Title).into_owned(),
            description: i18n.msg(ShortcutsHudKey::EntryProfiles19Desc).into_owned(),
            keycaps: profile_keys,
            category: ShortcutCategory::Tabs,
            icon_path: Some(IconName::Terminal.asset_path().to_string()),
            is_customized: false,
            is_unbound: false,
            has_conflict: false,
        });
    }

    // Surface live Windows/Linux terminal clipboard shortcuts that depend on `TerminalSettings`.
    if !is_macos {
        let term_bucket = &mut buckets[ShortcutCategory::TerminalClipboard.index()];
        if terminal_settings.smart_ctrl_c {
            term_bucket.push(ShortcutEntry {
                command_id: None,
                title: i18n.msg(ShortcutsHudKey::EntrySmartCtrlCTitle).into_owned(),
                description: i18n.msg(ShortcutsHudKey::EntrySmartCtrlCDesc).into_owned(),
                keycaps: vec!["Ctrl".to_string(), "C".to_string()],
                category: ShortcutCategory::TerminalClipboard,
                icon_path: Some(IconName::Copy.asset_path().to_string()),
                is_customized: false,
                is_unbound: false,
                has_conflict: false,
            });
        }
        if terminal_settings.ctrl_v_paste {
            term_bucket.push(ShortcutEntry {
                command_id: None,
                title: i18n.msg(ShortcutsHudKey::EntryCtrlVPasteTitle).into_owned(),
                description: i18n.msg(ShortcutsHudKey::EntryCtrlVPasteDesc).into_owned(),
                keycaps: vec!["Ctrl".to_string(), "V".to_string()],
                category: ShortcutCategory::TerminalClipboard,
                icon_path: Some(IconName::ClipboardPaste.asset_path().to_string()),
                is_customized: false,
                is_unbound: false,
                has_conflict: false,
            });
        }
        term_bucket.push(ShortcutEntry {
            command_id: None,
            title: i18n.msg(ShortcutsHudKey::EntryLegacyCopyTitle).into_owned(),
            description: i18n.msg(ShortcutsHudKey::EntryLegacyCopyDesc).into_owned(),
            keycaps: vec!["Ctrl".to_string(), "Ins".to_string()],
            category: ShortcutCategory::TerminalClipboard,
            icon_path: Some(IconName::Copy.asset_path().to_string()),
            is_customized: false,
            is_unbound: false,
            has_conflict: false,
        });
        term_bucket.push(ShortcutEntry {
            command_id: None,
            title: i18n
                .msg(ShortcutsHudKey::EntryLegacyPasteTitle)
                .into_owned(),
            description: i18n.msg(ShortcutsHudKey::EntryLegacyPasteDesc).into_owned(),
            keycaps: vec!["Shift".to_string(), "Ins".to_string()],
            category: ShortcutCategory::TerminalClipboard,
            icon_path: Some(IconName::ClipboardPaste.asset_path().to_string()),
            is_customized: false,
            is_unbound: false,
            has_conflict: false,
        });
    }

    let query_tokens: Vec<String> = query
        .split_whitespace()
        .map(str::to_lowercase)
        .filter(|t| !t.is_empty())
        .collect();

    let mut out = Vec::with_capacity(ShortcutCategory::ALL.len());
    for category in ShortcutCategory::ALL {
        let cat_label_lower = i18n.msg(category.key()).to_lowercase();
        let mut entries = std::mem::take(&mut buckets[category.index()]);
        if !query_tokens.is_empty() {
            entries.retain(|entry| matches_query(entry, &cat_label_lower, &query_tokens));
        }
        if !entries.is_empty() {
            out.push((category, entries));
        }
    }
    out
}

fn matches_query(entry: &ShortcutEntry, category_lower: &str, tokens: &[String]) -> bool {
    let title_lower = entry.title.to_lowercase();
    let desc_lower = entry.description.to_lowercase();
    let keys_lower = entry.keycaps.join(" ").to_lowercase();
    let keys_plus_lower = entry.keycaps.join("+").to_lowercase();
    let id_lower = entry
        .command_id
        .as_ref()
        .map(|id| id.as_str().to_lowercase());

    tokens.iter().all(|tok| {
        title_lower.contains(tok)
            || desc_lower.contains(tok)
            || category_lower.contains(tok)
            || keys_lower.contains(tok)
            || keys_plus_lower.contains(tok)
            || id_lower.as_deref().is_some_and(|id| id.contains(tok))
    })
}

fn localized_command_title<'a>(spec: &'a CommandSpec, i18n: &I18nSnapshot) -> Cow<'a, str> {
    if let Some(found) = i18n.get_parts(&["cmd.", spec.id.as_str(), ".title"]) {
        return found.into_cow();
    }
    Cow::Borrowed(spec.title.as_str())
}

fn localized_command_description<'a>(spec: &'a CommandSpec, i18n: &I18nSnapshot) -> Cow<'a, str> {
    if let Some(found) = i18n.get_parts(&["cmd.", spec.id.as_str(), ".desc"]) {
        return found.into_cow();
    }
    Cow::Borrowed(spec.description.as_str())
}

/// Maps any core or plugin command cleanly into one of the six HUD categories.
pub fn classify_command(spec: &CommandSpec) -> ShortcutCategory {
    let id = spec.id.as_str();
    let owner = spec.owner.as_str();
    let cat_lower = spec.category.to_ascii_lowercase();

    if owner == "pawsh.split_panes"
        || id.starts_with("split.")
        || id.starts_with("pawsh.split_panes.")
    {
        return ShortcutCategory::SplitPanes;
    }

    if owner == "pawsh.tabs"
        || id.starts_with("tabs.")
        || matches!(
            id,
            "core.new_tab"
                | "core.reopen_closed_tab"
                | "core.close_tab"
                | "core.next_tab"
                | "core.prev_tab"
                | "core.select_tab_1_9"
                | "core.new_window"
                | "core.toggle_always_on_top"
                | "core.toggle_quake_window"
                | "core.minimize_to_tray"
                | "core.quit"
        )
        || id.starts_with("core.profile.")
    {
        return ShortcutCategory::Tabs;
    }

    if matches!(
        owner,
        "pawsh.ssh" | "pawsh.sftp" | "pawsh.scp" | "pawsh.ssh_tunnels"
    ) || id.starts_with("ssh.")
        || id.starts_with("sftp.")
        || id.starts_with("scp.")
        || id.starts_with("tunnels.")
    {
        return ShortcutCategory::SshRemote;
    }

    if matches!(
        owner,
        "pawsh.search" | "pawsh.command_palette" | "pawsh.shortcuts_hud" | "pawsh.intellisense"
    ) || id.starts_with("search.")
        || id.starts_with("palette.")
        || id.starts_with("shortcuts_hud.")
        || id.starts_with("intellisense.")
    {
        return ShortcutCategory::SearchNavigation;
    }

    if matches!(owner, "pawsh.broadcast" | "pawsh.command_blocks")
        || id.starts_with("broadcast.")
        || id.starts_with("blocks.")
        || matches!(
            id,
            "core.copy_selection"
                | "core.paste_clipboard"
                | "core.select_all"
                | "core.clear_scrollback"
                | "core.scroll_page_up"
                | "core.scroll_page_down"
                | "core.scroll_to_bottom"
                | "core.font_zoom_in"
                | "core.font_zoom_out"
                | "core.font_zoom_reset"
                | "core.toggle_local_profiles"
                | "core.refresh_local_profiles"
        )
    {
        return ShortcutCategory::TerminalClipboard;
    }

    match cat_lower.as_str() {
        "layout" => ShortcutCategory::SplitPanes,
        "window" => ShortcutCategory::Tabs,
        "ssh" | "remote" => ShortcutCategory::SshRemote,
        "navigation" | "search" => ShortcutCategory::SearchNavigation,
        "terminal" => ShortcutCategory::TerminalClipboard,
        _ => ShortcutCategory::AppearanceTools,
    }
}

fn extract_spec_keycaps(spec: &CommandSpec, is_macos: bool) -> Vec<String> {
    // Prefer structured GPUI `KeybindingSpec` so keycaps stay 100% uniform across plugins.
    for kb in &spec.keybindings {
        let chord = if is_macos { kb.macos } else { kb.other };
        if let Some(chord) = chord {
            let parsed = parse_keybinding_chord(chord, is_macos);
            if !parsed.is_empty() {
                return parsed;
            }
        }
    }

    // Fallback to platform hint string (used by Core built-in actions).
    let hint = if is_macos {
        spec.shortcut_hint_macos.as_deref()
    } else {
        spec.shortcut_hint_other.as_deref()
    };
    hint.map_or_else(Vec::new, |h| parse_shortcut_hint(h, is_macos))
}

/// Parses a GPUI keybinding chord (e.g. `"cmd-shift-enter"`, `"ctrl-alt-/"`, `"cmd--"`, `"shift-f3"`)
/// into crisp, uniform platform keycap labels.
pub fn parse_keybinding_chord(chord: &str, is_macos: bool) -> Vec<String> {
    let trimmed = chord.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }

    // Preserve literal minus key at the end of a chord (e.g. `"cmd--"`, `"ctrl-shift--"`).
    let (prefix_str, trailing_minus) = if trimmed == "-" {
        ("", true)
    } else if let Some(prefix) = trimmed.strip_suffix("--") {
        (prefix, true)
    } else {
        (trimmed, false)
    };

    let mut out = Vec::new();
    for raw_part in prefix_str.split('-').filter(|p| !p.is_empty()) {
        out.push(format_chord_token(raw_part, is_macos));
    }
    if trailing_minus {
        out.push("-".to_string());
    }
    out
}

/// Parses a human-readable shortcut hint string (e.g. `"Ctrl+Shift+T"`, `"Ctrl++"`, `"⌘⌥→"`,
/// `"^⇧K"`, `"⇧F3"`, `"⌘] / ^Tab"`) into crisp platform keycap labels.
pub fn parse_shortcut_hint(hint: &str, is_macos: bool) -> Vec<String> {
    // When multiple alternatives are listed (e.g. `"⌘] / ^Tab"`), display the primary chord.
    let primary = hint.split(" / ").next().unwrap_or(hint).trim();
    if primary.is_empty() {
        return Vec::new();
    }

    // Handle explicit `+`-delimited chords (e.g. `"Ctrl+Shift+T"`, `"Ctrl++"`, `"Alt+1–9"`),
    // while keeping compact glyph chords like `"⌘+"` / `"⌘⇧+"` handled by the glyph branch below.
    let starts_with_symbol = primary.starts_with(['⌘', '⌃', '⌥', '⇧', '^']);
    if !starts_with_symbol && primary.contains('+') {
        let (prefix_str, trailing_plus) = if primary == "+" {
            ("", true)
        } else if let Some(prefix) = primary.strip_suffix("++") {
            (prefix, true)
        } else {
            (primary, false)
        };

        let mut out = Vec::new();
        for part in prefix_str.split('+').filter(|p| !p.is_empty()) {
            out.push(normalize_hint_token(part, is_macos));
        }
        if trailing_plus {
            out.push("+".to_string());
        }
        return out;
    }

    // Peel compact modifier symbols (`⌘`, `⌃`, `^`, `⌥`, `⇧`) from the front of the hint.
    let mut out = Vec::new();
    let mut rest = primary;
    loop {
        if let Some(after) = rest.strip_prefix('⌘') {
            out.push(if is_macos { "⌘" } else { "Super" }.to_string());
            rest = after;
        } else if let Some(after) = rest.strip_prefix('⌃').or_else(|| rest.strip_prefix('^')) {
            out.push(if is_macos { "⌃" } else { "Ctrl" }.to_string());
            rest = after;
        } else if let Some(after) = rest.strip_prefix('⌥') {
            out.push(if is_macos { "⌥" } else { "Alt" }.to_string());
            rest = after;
        } else if let Some(after) = rest.strip_prefix('⇧') {
            out.push(if is_macos { "⇧" } else { "Shift" }.to_string());
            rest = after;
        } else {
            break;
        }
    }

    let tail = rest.trim();
    if !tail.is_empty() {
        out.push(normalize_hint_token(tail, is_macos));
    }
    out
}

fn format_chord_token(raw: &str, is_macos: bool) -> String {
    let lower = raw.to_ascii_lowercase();
    match lower.as_str() {
        "cmd" | "super" | "platform" | "secondary" => {
            if is_macos {
                "⌘".to_string()
            } else if cfg!(target_os = "windows") {
                "Win".to_string()
            } else {
                "Super".to_string()
            }
        }
        "ctrl" | "control" => if is_macos { "⌃" } else { "Ctrl" }.to_string(),
        "alt" | "opt" | "option" => if is_macos { "⌥" } else { "Alt" }.to_string(),
        "shift" => if is_macos { "⇧" } else { "Shift" }.to_string(),
        "fn" | "function" => "Fn".to_string(),
        "enter" | "return" => if is_macos { "↵" } else { "Enter" }.to_string(),
        "space" => "Space".to_string(),
        "tab" => if is_macos { "⇥" } else { "Tab" }.to_string(),
        "escape" | "esc" => "Esc".to_string(),
        "backspace" => if is_macos { "⌫" } else { "Backspace" }.to_string(),
        "delete" => if is_macos { "⌦" } else { "Del" }.to_string(),
        "left" => "←".to_string(),
        "right" => "→".to_string(),
        "up" => "↑".to_string(),
        "down" => "↓".to_string(),
        "pageup" => "PgUp".to_string(),
        "pagedown" => "PgDn".to_string(),
        "home" => "Home".to_string(),
        "end" => "End".to_string(),
        "insert" => "Ins".to_string(),
        s if s.len() == 1 => s.to_ascii_uppercase(),
        s if s.starts_with('f') && s.len() <= 3 && s[1..].bytes().all(|b| b.is_ascii_digit()) => {
            s.to_ascii_uppercase()
        }
        _ => raw.to_string(),
    }
}

fn normalize_hint_token(raw: &str, is_macos: bool) -> String {
    let trimmed = raw.trim();
    match trimmed.to_ascii_lowercase().as_str() {
        "ctrl" | "control" | "^" => if is_macos { "⌃" } else { "Ctrl" }.to_string(),
        "alt" | "opt" | "option" => if is_macos { "⌥" } else { "Alt" }.to_string(),
        "shift" => if is_macos { "⇧" } else { "Shift" }.to_string(),
        "cmd" | "command" => if is_macos { "⌘" } else { "Super" }.to_string(),
        "enter" | "return" | "↵" => if is_macos { "↵" } else { "Enter" }.to_string(),
        "tab" | "⇥" => if is_macos { "⇥" } else { "Tab" }.to_string(),
        "pageup" | "pgup" => "PgUp".to_string(),
        "pagedown" | "pgdn" => "PgDn".to_string(),
        "insert" | "ins" => "Ins".to_string(),
        "space" => "Space".to_string(),
        _ => trimmed.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n;
    use pawsh_core::{I18nRegistry, Locale, PluginId};
    use pawsh_plugin_api::KeybindingSpec;

    fn test_i18n(locale: Locale) -> std::sync::Arc<I18nSnapshot> {
        let reg = I18nRegistry::new();
        reg.register_bundles(&PluginId::from(crate::PLUGIN_ID), i18n::BUNDLES);
        reg.set_locale(locale);
        reg.snapshot()
    }

    #[test]
    fn keycap_parsers_handle_chords_and_hints_across_platforms() {
        assert_eq!(
            parse_keybinding_chord("cmd-shift-enter", true),
            vec!["⌘", "⇧", "↵"]
        );
        assert_eq!(
            parse_keybinding_chord("ctrl-shift-enter", false),
            vec!["Ctrl", "Shift", "Enter"]
        );
        assert_eq!(parse_keybinding_chord("cmd--", true), vec!["⌘", "-"]);
        assert_eq!(
            parse_keybinding_chord("ctrl-shift--", false),
            vec!["Ctrl", "Shift", "-"]
        );
        assert_eq!(
            parse_keybinding_chord("ctrl-alt-/", false),
            vec!["Ctrl", "Alt", "/"]
        );
        assert_eq!(
            parse_keybinding_chord("shift-f3", false),
            vec!["Shift", "F3"]
        );
        assert_eq!(
            parse_keybinding_chord("cmd-alt-right", true),
            vec!["⌘", "⌥", "→"]
        );

        assert_eq!(parse_shortcut_hint("Ctrl++", false), vec!["Ctrl", "+"]);
        assert_eq!(parse_shortcut_hint("Ctrl+-", false), vec!["Ctrl", "-"]);
        assert_eq!(
            parse_shortcut_hint("Ctrl+Shift+T", false),
            vec!["Ctrl", "Shift", "T"]
        );
        assert_eq!(parse_shortcut_hint("Alt+1–9", false), vec!["Alt", "1–9"]);
        assert_eq!(parse_shortcut_hint("⌘+", true), vec!["⌘", "+"]);
        assert_eq!(parse_shortcut_hint("⌘⇧+", true), vec!["⌘", "⇧", "+"]);
        assert_eq!(parse_shortcut_hint("⌘⇧A", true), vec!["⌘", "⇧", "A"]);
        assert_eq!(parse_shortcut_hint("⌘] / ^Tab", true), vec!["⌘", "]"]);
        assert_eq!(
            parse_shortcut_hint("^⇧K", false),
            vec!["Ctrl", "Shift", "K"]
        );
        assert_eq!(parse_shortcut_hint("⇧F3", false), vec!["Shift", "F3"]);
    }

    #[test]
    fn catalog_collapses_profiles_reflects_disabled_plugins_and_filters() {
        let i18n = test_i18n(Locale::En);
        let mut cmds = CommandRegistry::new();
        cmds.register(
            CommandSpec::new("core.new_tab", "pawsh.core", "New Local Terminal Tab")
                .with_category("Terminal")
                .with_shortcut_hints("⌘T", "Ctrl+Shift+T"),
        );
        for idx in 0..4 {
            cmds.register(
                CommandSpec::new(
                    format!("core.profile.{idx}"),
                    "pawsh.core",
                    format!("Open Profile: Shell {idx}"),
                )
                .with_category("Terminal")
                .with_shortcut_hints(format!("⌘⌥{}", idx + 1), format!("Ctrl+Shift+{}", idx + 1)),
            );
        }
        cmds.register(
            CommandSpec::new("split.right", "pawsh.split_panes", "Split Right")
                .with_category("Layout")
                .with_keybinding(KeybindingSpec::new("cmd-d", "ctrl-shift-d"))
                .with_shortcut_hints("⌘D", "^⇧D"),
        );
        cmds.register(
            CommandSpec::new("core.open_about", "pawsh.core", "About Pawsh")
                .with_category("Preferences"),
        );

        let term_settings = TerminalSettings {
            smart_ctrl_c: true,
            ctrl_v_paste: false,
            ..TerminalSettings::default()
        };

        let groups =
            build_shortcuts_catalog_for_platform(&cmds, &term_settings, &i18n, false, "", false);

        // Tabs has New Tab + single collapsed Open Local Profile 1–9
        let tabs = groups
            .iter()
            .find(|(c, _)| *c == ShortcutCategory::Tabs)
            .expect("Tabs category present");
        assert_eq!(tabs.1.len(), 2);
        assert!(tabs.1.iter().any(|e| e.title == "Open Local Profile 1–9"));

        // Unbound command hidden when show_unbound == false
        assert!(
            !groups
                .iter()
                .flat_map(|(_, list)| list.iter())
                .any(|e| e.title == "About Pawsh")
        );

        // Smart Ctrl+C shown, Quick Paste hidden because ctrl_v_paste == false
        let term = groups
            .iter()
            .find(|(c, _)| *c == ShortcutCategory::TerminalClipboard)
            .expect("TerminalClipboard present");
        assert!(term.1.iter().any(|e| e.title == "Smart Copy / Interrupt"));
        assert!(!term.1.iter().any(|e| e.title == "Quick Paste"));

        // Unregistering split plugin removes SplitPanes category immediately
        cmds.unregister_plugin(&PluginId::from("pawsh.split_panes"));
        let after_disable =
            build_shortcuts_catalog_for_platform(&cmds, &term_settings, &i18n, false, "", false);
        assert!(
            !after_disable
                .iter()
                .any(|(c, _)| *c == ShortcutCategory::SplitPanes)
        );

        // Unbound commands included when show_unbound == true
        let with_unbound = build_shortcuts_catalog_for_platform(
            &cmds,
            &term_settings,
            &i18n,
            true,
            "about",
            false,
        );
        assert_eq!(with_unbound.len(), 1);
        assert_eq!(with_unbound[0].1[0].title, "About Pawsh");
    }
}
