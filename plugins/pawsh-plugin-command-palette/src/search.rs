//! Universal fuzzy search and ranking engine for `pawsh.command_palette`.
//!
//! Combines:
//! 1. Direct ad-hoc connection targets parsed by any active [`QuickConnectProvider`]
//!    (e.g. `ubuntu@10.0.1.42` or `ssh host -p 2222` when `pawsh.ssh` is enabled).
//! 2. Saved/imported entries from every active [`QuickConnectProvider`].
//! 3. All active commands in [`CommandRegistry`] (plus a fallback `"New Local Tab"` entry
//!    when no core/plugin command already provides one, so the palette always works cleanly
//!    even with zero transport plugins enabled).

use pawsh_core::{I18nSnapshot, LocalizedText};
use pawsh_plugin_api::{
    CommandId, CommandRegistry, CommandSpec, QuickConnectEntry, QuickConnectProvider,
    ServiceRegistry, SnippetProvider, SnippetSummary,
};
use std::borrow::Cow;
use std::collections::HashSet;
use std::sync::Arc;

use crate::CMD_TOGGLE_PALETTE;
use crate::i18n::PaletteKey;

/// Command prefix dispatched when launching a snippet from the Command Palette.
pub const CMD_SNIPPET_LAUNCH_PREFIX: &str = "pawsh.snippets.launch:";

/// Maximum number of snippets shown in the Command Palette when the query is empty so
/// snippets complement rather than crowd out workspace commands.
const EMPTY_QUERY_SNIPPET_LIMIT: usize = 6;

/// Grouping section displayed in the Command Palette results list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PaletteSection {
    DirectConnect,
    QuickConnect,
    Snippets,
    Commands,
}

impl PaletteSection {
    pub const fn label(self) -> &'static str {
        match self {
            Self::DirectConnect => "Direct Connect",
            Self::QuickConnect => "Quick Connect",
            Self::Snippets => "Snippets",
            Self::Commands => "Commands",
        }
    }

    pub const fn key(self) -> PaletteKey {
        match self {
            Self::DirectConnect => PaletteKey::SectionDirectConnect,
            Self::QuickConnect => PaletteKey::SectionQuickConnect,
            Self::Snippets => PaletteKey::SectionSnippets,
            Self::Commands => PaletteKey::SectionCommands,
        }
    }

    pub const fn i18n_key(self) -> &'static str {
        self.key().key()
    }
}

/// Resolves the active [`SnippetProvider`] registered in [`ServiceRegistry`] (if any).
pub fn resolve_snippet_provider(services: &ServiceRegistry) -> Option<Arc<dyn SnippetProvider>> {
    services
        .get::<Arc<dyn SnippetProvider>>()
        .map(|boxed| Arc::clone(&*boxed))
}

/// Builds the host command ID used to launch a snippet (`execute` vs `insert` mode).
///
/// Holding `Shift` flips the snippet's default `auto_execute` preference.
#[must_use]
pub fn snippet_launch_command_id(snippet: &SnippetSummary, shift_held: bool) -> CommandId {
    let execute = if shift_held {
        !snippet.auto_execute
    } else {
        snippet.auto_execute
    };
    let mode = if execute { "execute" } else { "insert" };
    CommandId::from(format!("{CMD_SNIPPET_LAUNCH_PREFIX}{mode}:{}", snippet.id))
}

/// Zero-allocation lookup for `cmd.<id>.title` returning a zero-copy [`LocalizedText`].
#[inline]
pub(crate) fn lookup_command_title(
    spec: &CommandSpec,
    i18n: &I18nSnapshot,
) -> Option<LocalizedText> {
    i18n.get_parts(&["cmd.", spec.id.as_str(), ".title"])
}

/// Zero-allocation lookup for `cmd.<id>.desc` returning a zero-copy [`LocalizedText`].
#[inline]
pub(crate) fn lookup_command_description(
    spec: &CommandSpec,
    i18n: &I18nSnapshot,
) -> Option<LocalizedText> {
    i18n.get_parts(&["cmd.", spec.id.as_str(), ".desc"])
}

/// Zero-allocation lookup for `cmd.category.<lower>` returning a zero-copy [`LocalizedText`].
pub(crate) fn lookup_command_category(
    spec: &CommandSpec,
    i18n: &I18nSnapshot,
) -> Option<LocalizedText> {
    let cat = spec.category.as_str();
    if cat.is_empty() {
        return None;
    }
    if cat.bytes().all(|b| !b.is_ascii_uppercase()) {
        return i18n.get_parts(&["cmd.category.", cat]);
    }
    if cat.len() <= 64 && cat.is_ascii() {
        let mut lower = [0u8; 64];
        for (dst, &src) in lower.iter_mut().zip(cat.as_bytes()) {
            *dst = src.to_ascii_lowercase();
        }
        if let Ok(lower_str) = std::str::from_utf8(&lower[..cat.len()]) {
            return i18n.get_parts(&["cmd.category.", lower_str]);
        }
    }
    let lower = cat.to_ascii_lowercase();
    i18n.get_parts(&["cmd.category.", &lower])
}

/// Resolves a localized command title via `cmd.<id>.title` if registered, else `spec.title`.
pub fn localized_command_title<'a>(
    spec: &'a CommandSpec,
    i18n: Option<&'a I18nSnapshot>,
) -> Cow<'a, str> {
    if let Some(snap) = i18n
        && let Some(found) = lookup_command_title(spec, snap)
    {
        return found.into_cow();
    }
    Cow::Borrowed(spec.title.as_str())
}

/// Resolves a localized command description via `cmd.<id>.desc` if registered, else `spec.description`.
pub fn localized_command_description<'a>(
    spec: &'a CommandSpec,
    i18n: Option<&'a I18nSnapshot>,
) -> Cow<'a, str> {
    if let Some(snap) = i18n
        && let Some(found) = lookup_command_description(spec, snap)
    {
        return found.into_cow();
    }
    Cow::Borrowed(spec.description.as_str())
}

/// Resolves a localized command category via `cmd.category.<lower>` if registered, else `spec.category`.
pub fn localized_command_category<'a>(
    spec: &'a CommandSpec,
    i18n: Option<&'a I18nSnapshot>,
) -> Cow<'a, str> {
    if let Some(snap) = i18n
        && let Some(found) = lookup_command_category(spec, snap)
    {
        return found.into_cow();
    }
    Cow::Borrowed(spec.category.as_str())
}

/// Unified result row inside the Command Palette & Quick Connect modal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PaletteItem {
    QuickConnect(Box<QuickConnectEntry>),
    Snippet(SnippetSummary),
    Command(CommandSpec),
    OpenLocalTab,
}

impl PaletteItem {
    pub fn section(&self) -> PaletteSection {
        match self {
            Self::QuickConnect(entry) if entry.is_direct => PaletteSection::DirectConnect,
            Self::QuickConnect(_) => PaletteSection::QuickConnect,
            Self::Snippet(_) => PaletteSection::Snippets,
            Self::Command(_) | Self::OpenLocalTab => PaletteSection::Commands,
        }
    }
}

/// Returns `true` if `query` (outside `>` command mode) is recognized as a direct connection
/// target by at least one active [`QuickConnectProvider`].
pub fn has_direct_target(query: &str, providers: &[Arc<dyn QuickConnectProvider>]) -> bool {
    let trimmed = query.trim();
    if trimmed.is_empty() || trimmed.starts_with('>') {
        return false;
    }
    providers
        .iter()
        .any(|provider| provider.parse_direct_target(trimmed).is_some())
}

/// Computes a multi-token case-insensitive fuzzy match score for `query` against `haystack`.
///
/// Returns `Some(score)` where higher scores indicate stronger matches (exact > prefix >
/// contiguous substring > word/camelCase boundary > subsequence), or `None` if any query
/// token does not appear in order within `haystack`.
pub fn fuzzy_score(haystack: &str, query: &str) -> Option<i32> {
    let q = query.trim();
    if q.is_empty() {
        return Some(0);
    }

    let tokens: Vec<&str> = q.split_whitespace().collect();
    if tokens.is_empty() {
        return Some(0);
    }

    let hay_orig: Vec<char> = haystack.chars().collect();
    let hay_lower: Vec<char> = hay_orig.iter().flat_map(|c| c.to_lowercase()).collect();
    if hay_lower.is_empty() {
        return None;
    }
    let hay_str_lower: String = hay_lower.iter().collect();

    let mut total_score = 0i32;
    for token in tokens {
        let tok_lower: Vec<char> = token.chars().flat_map(char::to_lowercase).collect();
        if tok_lower.is_empty() {
            continue;
        }
        let token_score = score_single_token(&hay_orig, &hay_lower, &hay_str_lower, &tok_lower)?;
        total_score += token_score;
    }

    // Gentle preference for shorter, more specific labels.
    total_score -= i32::try_from(hay_lower.len().min(80)).unwrap_or(80) / 4;
    Some(total_score)
}

fn score_single_token(
    hay_orig: &[char],
    hay_lower: &[char],
    hay_str_lower: &str,
    tok_lower: &[char],
) -> Option<i32> {
    if tok_lower.len() > hay_lower.len() {
        return None;
    }

    let tok_str: String = tok_lower.iter().collect();
    let mut bonus = 0i32;
    if hay_str_lower == tok_str {
        bonus += 1000;
    } else if hay_str_lower.starts_with(&tok_str) {
        bonus += 450;
    } else if let Some(pos) = hay_str_lower.find(&tok_str) {
        bonus += 220;
        if pos == 0 || is_word_boundary_byte(hay_str_lower, pos) {
            bonus += 60;
        }
    }

    // Greedy subsequence scan preferring word boundaries and consecutive runs.
    let mut score = bonus;
    let mut h_idx = 0usize;
    let mut last_match: Option<usize> = None;
    let mut consecutive = 0i32;

    for &tc in tok_lower {
        let mut found: Option<usize> = None;
        let mut fallback: Option<usize> = None;

        for (idx, &ch) in hay_lower.iter().enumerate().skip(h_idx) {
            if ch == tc {
                if fallback.is_none() {
                    fallback = Some(idx);
                }
                let is_consec = last_match.is_some_and(|prev| prev + 1 == idx);
                let is_boundary = is_char_boundary(hay_orig, idx);
                if is_consec || is_boundary {
                    found = Some(idx);
                    break;
                }
            }
        }

        let matched_idx = found.or(fallback)?;
        score += 12;

        if let Some(prev) = last_match {
            if matched_idx == prev + 1 {
                consecutive += 1;
                score += 18 + (consecutive * 4).min(24);
            } else {
                consecutive = 0;
                let gap = i32::try_from(matched_idx - prev - 1).unwrap_or(18);
                score -= gap.min(18);
            }
        } else if matched_idx == 0 {
            score += 45;
        } else {
            score -= i32::try_from(matched_idx).unwrap_or(24).min(24);
        }

        if is_char_boundary(hay_orig, matched_idx) {
            score += 35;
        } else if is_camel_boundary(hay_orig, matched_idx) {
            score += 25;
        }

        last_match = Some(matched_idx);
        h_idx = matched_idx + 1;
    }

    Some(score)
}

#[inline]
fn is_separator(c: char) -> bool {
    matches!(c, ' ' | '-' | '_' | '.' | '/' | ':' | '@' | '>')
}

#[inline]
fn is_char_boundary(chars: &[char], idx: usize) -> bool {
    idx == 0
        || chars
            .get(idx.saturating_sub(1))
            .is_some_and(|&c| is_separator(c))
}

#[inline]
fn is_camel_boundary(chars: &[char], idx: usize) -> bool {
    if idx == 0 {
        return false;
    }
    match (chars.get(idx - 1), chars.get(idx)) {
        (Some(&prev), Some(&curr)) => prev.is_lowercase() && curr.is_uppercase(),
        _ => false,
    }
}

fn is_word_boundary_byte(hay_lower: &str, byte_pos: usize) -> bool {
    hay_lower[..byte_pos]
        .chars()
        .next_back()
        .is_none_or(is_separator)
}

fn score_command(spec: &CommandSpec, query: &str, i18n: Option<&I18nSnapshot>) -> Option<i32> {
    if query.is_empty() {
        return Some(0);
    }

    let mut best: Option<i32> = None;

    if let Some(s) = fuzzy_score(&spec.title, query) {
        best = Some(best.map_or(s * 2 + 120, |b| b.max(s * 2 + 120)));
    }
    if let Some(s) = fuzzy_score(&spec.description, query) {
        best = Some(best.map_or(s + 30, |b| b.max(s + 30)));
    }
    if let Some(s) = fuzzy_score(&spec.category, query) {
        best = Some(best.map_or(s + 20, |b| b.max(s + 20)));
    }
    if let Some(s) = fuzzy_score(spec.id.as_str(), query) {
        best = Some(best.map_or(s, |b| b.max(s)));
    }

    if let Some(snap) = i18n {
        let loc_title = localized_command_title(spec, Some(snap));
        if loc_title.as_ref() != spec.title.as_str()
            && let Some(s) = fuzzy_score(&loc_title, query)
        {
            best = Some(best.map_or(s * 2 + 120, |b| b.max(s * 2 + 120)));
        }
        let loc_desc = localized_command_description(spec, Some(snap));
        if loc_desc.as_ref() != spec.description.as_str()
            && let Some(s) = fuzzy_score(&loc_desc, query)
        {
            best = Some(best.map_or(s + 30, |b| b.max(s + 30)));
        }
        let loc_cat = localized_command_category(spec, Some(snap));
        if loc_cat.as_ref() != spec.category.as_str()
            && let Some(s) = fuzzy_score(&loc_cat, query)
        {
            best = Some(best.map_or(s + 20, |b| b.max(s + 20)));
        }
    }

    // Support cross-field queries such as "layout right" or "view status".
    if best.is_none() && query.contains(char::is_whitespace) {
        let combined = format!(
            "{} {} {} {}",
            spec.category,
            spec.title,
            spec.description,
            spec.id.as_str()
        );
        if let Some(s) = fuzzy_score(&combined, query) {
            best = Some(s);
        }
    }

    best
}

fn score_quick_connect(entry: &QuickConnectEntry, query: &str) -> Option<i32> {
    if query.is_empty() {
        return Some(if entry.favorite { 40 } else { 0 });
    }

    let mut best: Option<i32> = None;
    if let Some(s) = fuzzy_score(&entry.title, query) {
        best = Some(best.map_or(s * 2 + 120, |b| b.max(s * 2 + 120)));
    }
    if let Some(s) = fuzzy_score(&entry.subtitle, query) {
        best = Some(best.map_or(s + 50, |b| b.max(s + 50)));
    }
    if let Some(badge) = &entry.badge
        && let Some(s) = fuzzy_score(badge, query)
    {
        best = Some(best.map_or(s + 15, |b| b.max(s + 15)));
    }
    if best.is_none() && query.contains(char::is_whitespace) {
        let combined = format!(
            "{} {} {}",
            entry.title,
            entry.subtitle,
            entry.badge.as_deref().unwrap_or("")
        );
        if let Some(s) = fuzzy_score(&combined, query) {
            best = Some(s);
        }
    }

    best.map(|s| s + if entry.favorite { 40 } else { 0 })
}

fn score_snippet(snippet: &SnippetSummary, query: &str) -> Option<i32> {
    if query.is_empty() {
        return Some(0);
    }

    let mut best: Option<i32> = None;
    if let Some(s) = fuzzy_score(&snippet.title, query) {
        best = Some(best.map_or(s * 2 + 120, |b| b.max(s * 2 + 120)));
    }
    if let Some(s) = fuzzy_score(&snippet.command, query) {
        best = Some(best.map_or(s + 70, |b| b.max(s + 70)));
    }
    if !snippet.description.is_empty()
        && let Some(s) = fuzzy_score(&snippet.description, query)
    {
        best = Some(best.map_or(s + 40, |b| b.max(s + 40)));
    }
    if let Some(folder) = &snippet.folder
        && let Some(s) = fuzzy_score(folder, query)
    {
        best = Some(best.map_or(s + 25, |b| b.max(s + 25)));
    }
    for tag in &snippet.tags {
        if let Some(s) = fuzzy_score(tag, query) {
            best = Some(best.map_or(s + 30, |b| b.max(s + 30)));
        }
    }
    if best.is_none() && query.contains(char::is_whitespace) {
        let combined = format!(
            "{} {} {} {} {}",
            snippet.folder.as_deref().unwrap_or(""),
            snippet.title,
            snippet.command,
            snippet.description,
            snippet.tags.join(" ")
        );
        if let Some(s) = fuzzy_score(&combined, query) {
            best = Some(s);
        }
    }
    best
}

fn has_local_tab_command(commands: &CommandRegistry) -> bool {
    commands.all().iter().any(|c| {
        let id = c.id.as_str().to_ascii_lowercase();
        let title = c.title.to_ascii_lowercase();
        title == "new local tab"
            || id.ends_with("new_local_tab")
            || id.ends_with("new_tab")
            || id == "tab.new"
            || id == "local.new_tab"
    })
}

/// Builds the ranked list of [`PaletteItem`]s from all active commands and all active
/// [`QuickConnectProvider`]s.
///
/// - Queries beginning with `>` enter **Commands-only mode** (ignoring quick-connect targets).
/// - Works cleanly when `providers` is empty (e.g. `pawsh.ssh` disabled).
pub fn build_palette_items(
    query: &str,
    commands: &CommandRegistry,
    providers: &[Arc<dyn QuickConnectProvider>],
) -> Vec<PaletteItem> {
    build_palette_items_i18n(query, commands, providers, None)
}

/// Locale-aware variant of [`build_palette_items`] matching both canonical English command names
/// and active localized titles/descriptions/categories (e.g. `zh-CN`).
pub fn build_palette_items_i18n(
    query: &str,
    commands: &CommandRegistry,
    providers: &[Arc<dyn QuickConnectProvider>],
    i18n: Option<&I18nSnapshot>,
) -> Vec<PaletteItem> {
    build_palette_items_with_snippets(query, commands, providers, None, i18n)
}

/// Full palette builder integrating [`QuickConnectProvider`]s, optional [`SnippetProvider`]
/// fuzzy search results, and localized [`CommandRegistry`] entries.
pub fn build_palette_items_with_snippets(
    query: &str,
    commands: &CommandRegistry,
    providers: &[Arc<dyn QuickConnectProvider>],
    snippet_provider: Option<&dyn SnippetProvider>,
    i18n: Option<&I18nSnapshot>,
) -> Vec<PaletteItem> {
    let trimmed = query.trim();
    let command_only = trimmed.starts_with('>');
    let cmd_query = trimmed.strip_prefix('>').unwrap_or(trimmed).trim();

    let mut items = Vec::new();

    if !command_only && !providers.is_empty() {
        let mut seen_direct: HashSet<(String, String)> = HashSet::new();

        // 1. Direct ad-hoc targets (e.g. user@host:port) from active providers.
        if !trimmed.is_empty() {
            for provider in providers {
                if let Some(mut entry) = provider.parse_direct_target(trimmed) {
                    entry.is_direct = true;
                    let key = (entry.provider_id.clone(), entry.id.clone());
                    if seen_direct.insert(key) {
                        items.push(PaletteItem::QuickConnect(Box::new(entry)));
                    }
                }
            }
        }

        // 2. Saved/imported provider entries with fuzzy ranking and acronym fallback.
        let mut seen_entries: HashSet<(String, String)> = HashSet::new();
        let mut scored_entries: Vec<(i32, bool, String, QuickConnectEntry)> = Vec::new();

        for provider in providers {
            let mut candidates = provider.search_entries(trimmed);
            let used_fallback = candidates.is_empty() && !trimmed.is_empty();
            if used_fallback {
                candidates = provider.search_entries("");
            }

            for mut entry in candidates {
                entry.is_direct = false;
                let key = (entry.provider_id.clone(), entry.id.clone());
                if seen_direct.contains(&key) || !seen_entries.insert(key) {
                    continue;
                }

                let score = match score_quick_connect(&entry, trimmed) {
                    Some(s) => s,
                    // If the provider matched directly on an internal field (e.g. tags), keep it.
                    None if !used_fallback => {
                        if entry.favorite {
                            40
                        } else {
                            0
                        }
                    }
                    None => continue,
                };

                let sort_name = entry.title.to_ascii_lowercase();
                let fav = entry.favorite;
                scored_entries.push((score, fav, sort_name, entry));
            }
        }

        scored_entries.sort_by(|a, b| {
            b.0.cmp(&a.0)
                .then_with(|| b.1.cmp(&a.1))
                .then_with(|| a.2.cmp(&b.2))
        });

        for (_, _, _, entry) in scored_entries {
            items.push(PaletteItem::QuickConnect(Box::new(entry)));
        }
    }

    // 2.5. Reusable command snippets from optional `SnippetProvider` service (`pawsh.snippets`).
    if !command_only && let Some(provider) = snippet_provider {
        let mut candidates = provider.search_snippets(trimmed);
        let used_fallback = candidates.is_empty() && !trimmed.is_empty();
        if used_fallback {
            candidates = provider.search_snippets("");
        }

        let mut seen_snippets: HashSet<String> = HashSet::new();
        let mut scored_snippets: Vec<(i32, usize, String, SnippetSummary)> = Vec::new();
        for (idx, snippet) in candidates.into_iter().enumerate() {
            if !seen_snippets.insert(snippet.id.clone()) {
                continue;
            }
            let score = match score_snippet(&snippet, trimmed) {
                Some(s) => s,
                None if !used_fallback => 0,
                None => continue,
            };
            let sort_name = snippet.title.to_ascii_lowercase();
            scored_snippets.push((score, idx, sort_name, snippet));
        }

        if !trimmed.is_empty() {
            scored_snippets.sort_by(|a, b| {
                b.0.cmp(&a.0)
                    .then_with(|| a.2.cmp(&b.2))
                    .then_with(|| a.1.cmp(&b.1))
            });
        }

        let limit = if trimmed.is_empty() {
            EMPTY_QUERY_SNIPPET_LIMIT
        } else {
            scored_snippets.len()
        };
        for (_, _, _, snippet) in scored_snippets.into_iter().take(limit) {
            items.push(PaletteItem::Snippet(snippet));
        }
    }

    // 3. Active workspace & plugin commands (plus fallback "New Local Tab" if not already present).
    let mut scored_commands: Vec<(i32, usize, PaletteItem)> = Vec::new();
    let mut order_idx = 0usize;

    if !has_local_tab_command(commands) {
        let fallback_score = if cmd_query.is_empty() {
            Some(0)
        } else {
            let combined = "Terminal New Local Tab Open a new local PTY shell tab";
            let mut best = fuzzy_score("New Local Tab", cmd_query)
                .map(|s| s * 2 + 120)
                .or_else(|| fuzzy_score(combined, cmd_query));
            if let Some(snap) = i18n {
                let loc_title = snap.msg(PaletteKey::LocalTabTitle);
                let loc_desc = snap.msg(PaletteKey::LocalTabDesc);
                if let Some(s) = fuzzy_score(&loc_title, cmd_query) {
                    best = Some(best.map_or(s * 2 + 120, |b| b.max(s * 2 + 120)));
                } else if let Some(s) = fuzzy_score(&loc_desc, cmd_query) {
                    best = Some(best.map_or(s + 30, |b| b.max(s + 30)));
                }
            }
            best
        };
        if let Some(score) = fallback_score {
            scored_commands.push((score, order_idx, PaletteItem::OpenLocalTab));
            order_idx += 1;
        }
    }

    for spec in commands.palette_commands() {
        if spec.id.as_str() == CMD_TOGGLE_PALETTE {
            continue;
        }
        if let Some(score) = score_command(spec, cmd_query, i18n) {
            scored_commands.push((score, order_idx, PaletteItem::Command(spec.clone())));
            order_idx += 1;
        }
    }

    if !cmd_query.is_empty() {
        scored_commands.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    }

    for (_, _, item) in scored_commands {
        items.push(item);
    }

    items
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::SessionTarget;

    struct FakeSshProvider {
        entries: Vec<QuickConnectEntry>,
    }

    impl QuickConnectProvider for FakeSshProvider {
        fn provider_id(&self) -> &'static str {
            "ssh"
        }

        fn parse_direct_target(&self, query: &str) -> Option<QuickConnectEntry> {
            let trimmed = query.trim();
            if trimmed.contains('@') && !trimmed.ends_with('@') && !trimmed.contains(' ') {
                let mut target = SessionTarget::custom("ssh", trimmed, &trimmed).unwrap();
                target.subtitle = Some(trimmed.to_string());
                target.icon_path = Some("icons/server.svg".to_string());
                return Some(QuickConnectEntry {
                    id: format!("direct:{trimmed}"),
                    provider_id: "ssh".to_string(),
                    title: format!("Connect to {trimmed}"),
                    subtitle: trimmed.to_string(),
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

        fn search_entries(&self, query: &str) -> Vec<QuickConnectEntry> {
            let q = query.trim().to_ascii_lowercase();
            self.entries
                .iter()
                .filter(|e| {
                    q.is_empty()
                        || e.title.to_ascii_lowercase().contains(&q)
                        || e.subtitle.to_ascii_lowercase().contains(&q)
                })
                .cloned()
                .collect()
        }
    }

    fn make_entry(id: &str, title: &str, subtitle: &str, favorite: bool) -> QuickConnectEntry {
        let mut target = SessionTarget::custom("ssh", title, &id).unwrap();
        target.subtitle = Some(subtitle.to_string());
        target.icon_path = Some("icons/server.svg".to_string());
        QuickConnectEntry {
            id: id.to_string(),
            provider_id: "ssh".to_string(),
            title: title.to_string(),
            subtitle: subtitle.to_string(),
            badge: Some("Production".to_string()),
            icon_path: Some("icons/server.svg".to_string()),
            color_tag: Some("accent".to_string()),
            favorite,
            is_direct: false,
            target,
            edit_command: None,
            delete_command: None,
        }
    }

    #[test]
    fn fuzzy_scoring_ranks_exact_and_prefix_above_subsequence() {
        let exact = fuzzy_score("Split Right", "split right").unwrap();
        let prefix = fuzzy_score("Split Right", "split").unwrap();
        let acronym = fuzzy_score("Split Right", "sr").unwrap();
        let mid = fuzzy_score("Toggle Split Right Pane", "split").unwrap();

        assert!(exact > prefix);
        assert!(prefix > mid);
        assert!(acronym > 0);
        assert!(fuzzy_score("Split Right", "zzzz").is_none());
        // Multi-token query matches across words
        assert!(fuzzy_score("Split Pane Right", "sp ri").is_some());
        assert!(fuzzy_score("Split Pane Right", "sp zzz").is_none());
    }

    #[test]
    fn empty_providers_still_searches_commands_and_offers_local_tab() {
        let mut cmds = CommandRegistry::new();
        cmds.register(
            CommandSpec::new("split.right", "pawsh.split_panes", "Split Right")
                .with_description("Split focused pane side-by-side")
                .with_category("Layout"),
        );
        cmds.register(
            CommandSpec::new("status_bar.toggle", "pawsh.status_bar", "Toggle Status Bar")
                .with_description("Show or hide the bottom bar")
                .with_category("View"),
        );

        let all = build_palette_items("", &cmds, &[]);
        assert!(matches!(all.first(), Some(PaletteItem::OpenLocalTab)));
        assert_eq!(all.len(), 3);

        let local_only = build_palette_items("local shell", &cmds, &[]);
        assert_eq!(local_only, vec![PaletteItem::OpenLocalTab]);

        let split_match = build_palette_items("sr", &cmds, &[]);
        assert!(split_match.iter().any(|item| matches!(
            item,
            PaletteItem::Command(spec) if spec.id.as_str() == "split.right"
        )));
    }

    #[test]
    fn providers_surface_direct_targets_and_fuzzy_hosts_and_command_mode_hides_them() {
        let provider: Arc<dyn QuickConnectProvider> = Arc::new(FakeSshProvider {
            entries: vec![
                make_entry("1", "prod-api-01", "ubuntu@10.0.1.42", true),
                make_entry("2", "staging-db", "admin@10.0.2.10", false),
            ],
        });
        let mut cmds = CommandRegistry::new();
        cmds.register(CommandSpec::new(
            "split.right",
            "pawsh.split_panes",
            "Split Right",
        ));

        // Direct target appears first
        let direct_items = build_palette_items("root@192.168.1.9", &cmds, &[Arc::clone(&provider)]);
        assert!(matches!(
            direct_items.first(),
            Some(PaletteItem::QuickConnect(entry)) if entry.is_direct && entry.subtitle == "root@192.168.1.9"
        ));
        assert!(has_direct_target(
            "root@192.168.1.9",
            &[Arc::clone(&provider)]
        ));
        assert!(!has_direct_target(">split", &[Arc::clone(&provider)]));

        // Fuzzy acronym matches host even though FakeSshProvider::search_entries is substring-only
        let fuzzy_hosts = build_palette_items("pa01", &cmds, &[Arc::clone(&provider)]);
        assert!(fuzzy_hosts.iter().any(|item| matches!(
            item,
            PaletteItem::QuickConnect(entry) if !entry.is_direct && entry.title == "prod-api-01"
        )));

        // Command-only mode (`>`) suppresses all QuickConnect items
        let cmd_only = build_palette_items(">split", &cmds, &[provider]);
        assert!(
            cmd_only
                .iter()
                .all(|item| !matches!(item, PaletteItem::QuickConnect(_)))
        );
        assert!(cmd_only.iter().any(|item| matches!(
            item,
            PaletteItem::Command(spec) if spec.id.as_str() == "split.right"
        )));
    }

    struct FakeSnippetProvider {
        snippets: Vec<SnippetSummary>,
    }

    impl SnippetProvider for FakeSnippetProvider {
        fn search_snippets(&self, query: &str) -> Vec<SnippetSummary> {
            let q = query.trim().to_ascii_lowercase();
            self.snippets
                .iter()
                .filter(|s| {
                    q.is_empty()
                        || s.title.to_ascii_lowercase().contains(&q)
                        || s.command.to_ascii_lowercase().contains(&q)
                        || s.tags.iter().any(|t| t.to_ascii_lowercase().contains(&q))
                })
                .cloned()
                .collect()
        }
    }

    #[test]
    fn snippet_provider_integrates_fuzzy_search_and_respects_command_only_mode() {
        let sp = FakeSnippetProvider {
            snippets: vec![
                SnippetSummary {
                    id: "snip-docker-logs".to_string(),
                    title: "Tail Docker Logs".to_string(),
                    command: "docker logs -f --tail 100 {{container}}".to_string(),
                    description: "Stream container stdout/stderr".to_string(),
                    tags: vec!["docker".to_string(), "ops".to_string()],
                    folder: Some("Containers".to_string()),
                    auto_execute: true,
                },
                SnippetSummary {
                    id: "snip-git-clean".to_string(),
                    title: "Git Status Short".to_string(),
                    command: "git status -sb".to_string(),
                    description: "Compact branch and working tree status".to_string(),
                    tags: vec!["git".to_string()],
                    folder: None,
                    auto_execute: false,
                },
            ],
        };
        let cmds = CommandRegistry::new();

        // Fuzzy acronym "tdl" finds "Tail Docker Logs" via fallback scoring.
        let found = build_palette_items_with_snippets("tdl", &cmds, &[], Some(&sp), None);
        assert!(found.iter().any(|item| matches!(
            item,
            PaletteItem::Snippet(s) if s.id == "snip-docker-logs"
        )));

        // Command-only `>` prefix excludes snippets cleanly.
        let cmd_only = build_palette_items_with_snippets(">docker", &cmds, &[], Some(&sp), None);
        assert!(
            cmd_only
                .iter()
                .all(|item| !matches!(item, PaletteItem::Snippet(_)))
        );

        // Launch command ID respects `auto_execute` and flips on Shift.
        assert_eq!(
            snippet_launch_command_id(&sp.snippets[0], false).as_str(),
            "pawsh.snippets.launch:execute:snip-docker-logs"
        );
        assert_eq!(
            snippet_launch_command_id(&sp.snippets[0], true).as_str(),
            "pawsh.snippets.launch:insert:snip-docker-logs"
        );
        assert_eq!(
            snippet_launch_command_id(&sp.snippets[1], false).as_str(),
            "pawsh.snippets.launch:insert:snip-git-clean"
        );
        assert_eq!(
            snippet_launch_command_id(&sp.snippets[1], true).as_str(),
            "pawsh.snippets.launch:execute:snip-git-clean"
        );
    }

    #[test]
    fn localized_command_parts_and_local_tab_desc_resolve_cleanly() {
        let reg = pawsh_core::I18nRegistry::new();
        reg.register_bundles(
            &pawsh_core::PluginId::from(crate::PLUGIN_ID),
            crate::i18n::BUNDLES,
        );
        reg.set_locale(pawsh_core::Locale::ZhCn);
        let zh = reg.snapshot();

        let spec = CommandSpec::new(
            CMD_TOGGLE_PALETTE,
            crate::PLUGIN_ID,
            "Command Palette & Quick Connect",
        )
        .with_description("Search active commands and quick-connect targets")
        .with_category("Navigation");

        assert_eq!(
            localized_command_title(&spec, Some(&zh)),
            "命令面板与快速连接"
        );
        assert_eq!(
            localized_command_description(&spec, Some(&zh)),
            "搜索命令与快速连接目标"
        );
        assert_eq!(localized_command_category(&spec, Some(&zh)), "导航");

        // `palette.local_tab.desc` resolves to localized description instead of dangling key string.
        let cmds = CommandRegistry::new();
        let zh_desc_hits = build_palette_items_i18n("打开新的本地", &cmds, &[], Some(&zh));
        assert_eq!(zh_desc_hits, vec![PaletteItem::OpenLocalTab]);
        let raw_key_hits = build_palette_items_i18n("local_tab.desc", &cmds, &[], Some(&zh));
        assert_eq!(raw_key_hits, Vec::<PaletteItem>::new());
    }
}
