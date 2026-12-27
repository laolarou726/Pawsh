//! Fast, arbitrary-text, bilingual (`en` + `zh-CN`) global search engine and UI for Core's
//! Preferences modal.
//!
//! Design highlights:
//! - **Two-level cache**: Level 1 caches the pre-normalized [`SettingsSearchIndex`] keyed by a
//!   lightweight [`SettingsIndexFingerprint`]; Level 2 caches ranked [`SettingsSearchResults`]
//!   keyed by `(index_generation, query, scope)`. Zero rebuilds on animation/hover frames and
//!   zero work while the search bar is empty.
//! - **Universal coverage**: Indexes all 5 Core built-in tabs (every section, control, option,
//!   preset, dynamic font chain, local profile, keybinding chord, plugin descriptor, and build/
//!   release info), all structured plugin [`SettingsSearchItem`] descriptors, and an automatic
//!   owner-scoped `i18n.keys_for_owner(&tab.owner)` fallback for external/future plugins.
//! - **UTF-8 / CJK-safe highlighting**: Case-folds per character while tracking original byte
//!   offsets so multi-byte / CJK / locale-expanding characters never panic on string slicing.

use crate::core_settings::{
    CoreKeybindingsUiState, TAB_ABOUT, TAB_KEYBINDINGS, TAB_PLUGINS, TAB_TERMINAL, TAB_WORKSPACE,
    classify_settings_tab_group, keybindings_tab,
};
use crate::i18n::{
    AppSettingsKey, classify_plugin_category, localized_plugin_desc, localized_plugin_name,
    plugin_meta,
};
use crate::updater::{UpdateSnapshot, UpdateStatus};
use gpui_kit::{
    AnyElement, App, Bounds, ElementId, FontWeight, HighlightStyle, Hsla, InteractiveElement,
    IntoElement, ParentElement, Pixels, ScrollHandle, SharedString, StatefulInteractiveElement,
    Styled, StyledText, Window, canvas, div, point, px,
};
use pawsh_components::{
    Badge, Button, ButtonVariant, Card, Chip, ControlSize, EmptyState, Icon, IconButton,
    IconSource, TextEditState, Tone,
};
use pawsh_config::{AudioBellMode, KeybindingConflict, KeybindingsConfig, LogConfig, UiSettings};
use pawsh_config::{TerminalSettings, UpdateSettings, WindowSettings, WorkspaceSettings};
use pawsh_core::{CoreKey, I18nSnapshot, Locale};
use pawsh_motion::{MotionPolicy, SmoothScrollExt, lerp_hsla, with_hover_motion};
use pawsh_plugin_api::{PluginState, SettingsSearchItem, SettingsTabDescriptor};
use pawsh_term::LocalProfileCatalog;
use pawsh_ui::icons::{ICON_INLINE, ICON_SM, IconName};
use pawsh_ui::theme_runtime::ResolvedTheme;
use pawsh_ui::ui_rem;
use pawsh_ui::{I18nUiExt, UiExtensionRegistry, WorkspaceRenderView, looks_like_i18n_key};
use rustc_hash::{FxHashMap, FxHasher};
use std::cell::{Cell, RefCell};
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

/// Maximum number of ranked results rendered in the DOM to keep scrolling instantaneous.
pub const MAX_DISPLAYED_RESULTS: usize = 60;

/// Scope filter chip for Preferences global search results.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SettingsSearchScope {
    #[default]
    All,
    Settings,
    Keybindings,
    Plugins,
}

impl SettingsSearchScope {
    pub const ALL: [Self; 4] = [Self::All, Self::Settings, Self::Keybindings, Self::Plugins];

    #[inline]
    pub const fn slug(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Settings => "settings",
            Self::Keybindings => "keybindings",
            Self::Plugins => "plugins",
        }
    }

    #[inline]
    pub const fn label_key(self) -> AppSettingsKey {
        match self {
            Self::All => AppSettingsKey::SettingsSearchScopeAll,
            Self::Settings => AppSettingsKey::SettingsSearchScopeSettings,
            Self::Keybindings => AppSettingsKey::SettingsSearchScopeKeybindings,
            Self::Plugins => AppSettingsKey::SettingsSearchScopePlugins,
        }
    }
}

/// Logical kind of a searchable Preferences entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SettingsSearchKind {
    Setting,
    Keybinding,
    Plugin,
}

impl SettingsSearchKind {
    #[inline]
    pub const fn matches_scope(self, scope: SettingsSearchScope) -> bool {
        match scope {
            SettingsSearchScope::All => true,
            SettingsSearchScope::Settings => matches!(self, Self::Setting),
            SettingsSearchScope::Keybindings => matches!(self, Self::Keybinding),
            SettingsSearchScope::Plugins => matches!(self, Self::Plugin),
        }
    }
}

/// Destination metadata activated when clicking a search result or pressing `Enter`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingsSearchJumpTarget {
    pub tab_id: String,
    pub anchor_id: Option<String>,
    pub title: String,
    pub prefill_sub_query: Option<String>,
}

/// Active section highlight displayed on a Core tab after jumping from a search result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingsHighlightTarget {
    pub tab_id: String,
    pub anchor_id: String,
    pub title: String,
}

/// Actions emitted by the Preferences global search bar, results pane, and jump banner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CoreSettingsSearchAction {
    FocusSearch {
        select_all: bool,
    },
    BlurSearch,
    SetSearchSelection {
        anchor: Option<usize>,
        cursor: usize,
    },
    ClearSearch,
    ShowResults,
    SetScope(SettingsSearchScope),
    SelectIndex(usize),
    ActivateResult(SettingsSearchJumpTarget),
    ClearHighlight,
}

pub type CoreSettingsSearchCallback = Rc<dyn Fn(CoreSettingsSearchAction, &mut Window, &mut App)>;

/// Lightweight fingerprint used to memoize [`SettingsSearchIndex`] rebuilds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SettingsIndexFingerprint {
    i18n_revision: u64,
    theme_gen: u64,
    plugin_config_revision: u64,
    tabs_hash: u64,
    commands_kb_hash: u64,
    plugins_hash: u64,
    dynamic_core_hash: u64,
}

/// Pre-normalized searchable record stored inside [`SettingsSearchIndex`].
#[derive(Clone, Debug)]
struct IndexedSettingRecord {
    kind: SettingsSearchKind,
    tab_id: String,
    tab_label: String,
    tab_label_lower: String,
    tab_icon: Option<IconSource>,
    anchor_id: Option<String>,
    section_label: Option<String>,
    section_lower: String,
    title: String,
    title_lower: String,
    /// `(display_text, lowercase_text)` pairs for the record's official localized title in
    /// other locales so bilingual queries (e.g. English query in `zh-CN` UI) rank at title tier
    /// rather than losing to untranslated substring matches.
    alt_titles: Vec<(String, String)>,
    description: Option<String>,
    description_lower: String,
    /// `(display_text, lowercase_text)` pairs for options, keywords, presets, bilingual aliases,
    /// and dynamic values.
    alt_texts: Vec<(String, String)>,
    combined_lower: String,
    badge_text: Option<String>,
    badge_tone: Tone,
    prefill_sub_query: Option<String>,
    is_tab_overview: bool,
}

#[derive(Debug)]
struct SettingsSearchIndex {
    generation: u64,
    fingerprint: SettingsIndexFingerprint,
    records: Vec<IndexedSettingRecord>,
}

/// A single ranked match returned by [`CoreSettingsSearchUiState::evaluate`].
#[derive(Clone, Debug)]
pub struct SettingsSearchMatch {
    pub kind: SettingsSearchKind,
    pub tab_id: String,
    pub tab_label: SharedString,
    pub tab_icon: Option<IconSource>,
    pub anchor_id: Option<String>,
    pub section_label: Option<SharedString>,
    pub title: SharedString,
    pub description: Option<SharedString>,
    pub matched_snippet: Option<SharedString>,
    pub badge_text: Option<SharedString>,
    pub badge_tone: Tone,
    pub prefill_sub_query: Option<String>,
    pub score: i32,
}

impl SettingsSearchMatch {
    #[must_use]
    pub fn jump_target(&self) -> SettingsSearchJumpTarget {
        SettingsSearchJumpTarget {
            tab_id: self.tab_id.clone(),
            anchor_id: self.anchor_id.clone(),
            title: self.title.to_string(),
            prefill_sub_query: self.prefill_sub_query.clone(),
        }
    }
}

/// Cached query evaluation output for a given `(index_generation, query, scope)`.
#[derive(Clone, Debug)]
pub struct SettingsSearchResults {
    pub index_generation: u64,
    pub query: String,
    pub scope: SettingsSearchScope,
    pub tokens: Vec<String>,
    pub total_all: usize,
    pub count_settings: usize,
    pub count_keybindings: usize,
    pub count_plugins: usize,
    pub tab_counts: FxHashMap<String, usize>,
    pub displayed: Vec<SettingsSearchMatch>,
    pub total_in_scope: usize,
}

impl SettingsSearchResults {
    #[inline]
    #[must_use]
    pub fn tab_match_count(&self, tab_id: &str) -> usize {
        self.tab_counts.get(tab_id).copied().unwrap_or(0)
    }

    #[inline]
    #[must_use]
    pub fn scope_count(&self, scope: SettingsSearchScope) -> usize {
        match scope {
            SettingsSearchScope::All => self.total_all,
            SettingsSearchScope::Settings => self.count_settings,
            SettingsSearchScope::Keybindings => self.count_keybindings,
            SettingsSearchScope::Plugins => self.count_plugins,
        }
    }

    /// Returns deduplicated `(anchor_id, label)` pairs that matched inside `tab_id`.
    #[must_use]
    pub fn anchors_for_tab(&self, tab_id: &str) -> Vec<(String, String)> {
        let mut seen = Vec::<(String, String)>::new();
        for item in &self.displayed {
            if item.tab_id != tab_id {
                continue;
            }
            if let Some(ref anchor) = item.anchor_id
                && !seen.iter().any(|(a, _)| a == anchor)
            {
                let label = item
                    .section_label
                    .as_ref()
                    .map_or_else(|| item.title.to_string(), ToString::to_string);
                seen.push((anchor.clone(), label));
            }
        }
        seen
    }
}

#[derive(Debug, Default)]
struct SettingsSearchCache {
    next_generation: u64,
    index: Option<SettingsSearchIndex>,
    results: Option<Arc<SettingsSearchResults>>,
}

/// Interactive UI state and memoized search cache owned by `CoreState`.
pub struct CoreSettingsSearchUiState {
    pub search_input: TextEditState,
    pub search_focused: bool,
    pub showing_results: bool,
    pub selected_index: usize,
    pub scope: SettingsSearchScope,
    pub highlighted_target: Option<SettingsHighlightTarget>,
    pub results_scroll: ScrollHandle,
    pub results_scroll_dirty: Cell<bool>,
    pub content_scroll: ScrollHandle,
    pub content_viewport_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub pending_anchor_scroll: Rc<Cell<bool>>,
    pub focused_a11y_node: Option<pawsh_ui::a11y::A11yNodeId>,
    plugin_config_revision: u64,
    cache: RefCell<SettingsSearchCache>,
}

impl Default for CoreSettingsSearchUiState {
    fn default() -> Self {
        Self {
            search_input: TextEditState::default(),
            search_focused: false,
            showing_results: false,
            selected_index: 0,
            scope: SettingsSearchScope::All,
            highlighted_target: None,
            results_scroll: ScrollHandle::new(),
            results_scroll_dirty: Cell::new(false),
            content_scroll: ScrollHandle::new(),
            content_viewport_bounds: Rc::new(Cell::new(None)),
            pending_anchor_scroll: Rc::new(Cell::new(false)),
            focused_a11y_node: None,
            plugin_config_revision: 0,
            cache: RefCell::new(SettingsSearchCache::default()),
        }
    }
}

impl CoreSettingsSearchUiState {
    /// Bumps the plugin configuration revision so dynamic plugin settings (rules, models, paths)
    /// re-index lazily on the next search evaluation with zero per-frame overhead.
    pub fn bump_plugin_config_revision(&mut self) {
        self.plugin_config_revision = self.plugin_config_revision.wrapping_add(1);
    }
}

impl std::fmt::Debug for CoreSettingsSearchUiState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CoreSettingsSearchUiState")
            .field("query", &self.search_input.text())
            .field("search_focused", &self.search_focused)
            .field("showing_results", &self.showing_results)
            .field("selected_index", &self.selected_index)
            .field("scope", &self.scope)
            .field("highlighted_target", &self.highlighted_target)
            .finish_non_exhaustive()
    }
}

impl CoreSettingsSearchUiState {
    /// Clears global search focus and collapses selection; returns `true` if previously focused.
    pub fn clear_input_focus(&mut self) -> bool {
        if self.search_focused {
            self.search_focused = false;
            self.search_input.collapse_selection();
            true
        } else {
            false
        }
    }

    /// Resets transient global search state when Preferences closes.
    pub fn reset_on_close(&mut self) {
        self.search_focused = false;
        self.search_input.clear();
        self.showing_results = false;
        self.selected_index = 0;
        self.scope = SettingsSearchScope::All;
        self.highlighted_target = None;
        self.results_scroll_dirty.set(false);
        self.pending_anchor_scroll.set(false);
        self.content_viewport_bounds.set(None);
    }

    /// Returns `true` when the trimmed search query is non-empty.
    #[inline]
    #[must_use]
    pub fn has_active_query(&self) -> bool {
        !self.search_input.text().trim().is_empty()
    }

    /// Returns the trimmed search query slice.
    #[inline]
    #[must_use]
    pub fn query_trimmed(&self) -> &str {
        self.search_input.text().trim()
    }

    /// Updates visibility, selection, and scroll state after mutating `search_input`.
    pub fn mark_query_changed(&mut self) {
        let active = self.has_active_query();
        self.showing_results = active;
        self.selected_index = 0;
        self.results_scroll_dirty.set(true);
        self.results_scroll.set_offset(point(px(0.0), px(0.0)));
        if !active {
            self.scope = SettingsSearchScope::All;
            self.highlighted_target = None;
            self.pending_anchor_scroll.set(false);
        }
    }

    /// Moves keyboard selection by `delta` within the cached displayed results with wrap-around.
    pub fn step_selection(&mut self, delta: isize) -> bool {
        let len = self
            .cache
            .borrow()
            .results
            .as_ref()
            .map_or(0, |r| r.displayed.len());
        if len == 0 {
            return false;
        }
        let len_i = isize::try_from(len).unwrap_or(isize::MAX);
        let cur_i = isize::try_from(self.selected_index.min(len - 1)).unwrap_or(0);
        let next_i = (cur_i + delta).rem_euclid(len_i);
        let next = usize::try_from(next_i).unwrap_or(0);
        let changed = next != self.selected_index;
        self.selected_index = next;
        self.results_scroll_dirty.set(true);
        changed
    }

    /// Returns the [`SettingsSearchJumpTarget`] of the currently highlighted result row.
    #[must_use]
    pub fn selected_jump_target(&self) -> Option<SettingsSearchJumpTarget> {
        let cache = self.cache.borrow();
        let results = cache.results.as_ref()?;
        let item = results
            .displayed
            .get(self.selected_index)
            .or_else(|| results.displayed.first())?;
        Some(item.jump_target())
    }

    /// Evaluates (or returns cached) ranked results for the current query and scope.
    #[must_use]
    pub fn evaluate(&self, ctx: &SettingsSearchContext<'_>) -> Arc<SettingsSearchResults> {
        let query = self.query_trimmed();
        let fingerprint = compute_index_fingerprint(ctx, self.plugin_config_revision);
        let mut cache = self.cache.borrow_mut();

        let needs_index = cache
            .index
            .as_ref()
            .is_none_or(|idx| idx.fingerprint != fingerprint);
        if needs_index {
            cache.next_generation = cache.next_generation.saturating_add(1);
            let generation = cache.next_generation;
            let records = build_settings_search_index(ctx);
            cache.index = Some(SettingsSearchIndex {
                generation,
                fingerprint,
                records,
            });
            cache.results = None;
        }

        let Some(ref index) = cache.index else {
            return Arc::new(SettingsSearchResults {
                index_generation: 0,
                query: query.to_string(),
                scope: self.scope,
                tokens: Vec::new(),
                total_all: 0,
                count_settings: 0,
                count_keybindings: 0,
                count_plugins: 0,
                tab_counts: FxHashMap::default(),
                displayed: Vec::new(),
                total_in_scope: 0,
            });
        };

        if let Some(ref cached) = cache.results
            && cached.index_generation == index.generation
            && cached.query == query
            && cached.scope == self.scope
        {
            return Arc::clone(cached);
        }

        let results = Arc::new(run_search_query(index, query, self.scope));
        cache.results = Some(Arc::clone(&results));
        results
    }

    /// Returns the last cached results if available without rebuilding anything.
    #[must_use]
    pub fn cached_results(&self) -> Option<Arc<SettingsSearchResults>> {
        self.cache.borrow().results.clone()
    }
}

/// Read-only context snapshot passed into [`CoreSettingsSearchUiState::evaluate`].
pub struct SettingsSearchContext<'a> {
    pub view: &'a WorkspaceRenderView<'a>,
    pub ui_extensions: &'a UiExtensionRegistry,
    pub keybindings_cfg: &'a KeybindingsConfig,
    pub keybinding_conflicts: &'a [KeybindingConflict],
    pub workspace_settings: &'a WorkspaceSettings,
    pub window_settings: &'a WindowSettings,
    pub ui_settings: &'a UiSettings,
    pub log_config: &'a LogConfig,
    pub log_dir: &'a Path,
    pub local_profiles: &'a LocalProfileCatalog,
    pub update_snapshot: &'a UpdateSnapshot,
    pub update_settings: &'a UpdateSettings,
}

fn compute_index_fingerprint(
    ctx: &SettingsSearchContext<'_>,
    plugin_config_revision: u64,
) -> SettingsIndexFingerprint {
    let mut tabs_h = FxHasher::default();
    for tab in ctx.ui_extensions.settings_tabs() {
        tab.id.hash(&mut tabs_h);
        tab.owner.hash(&mut tabs_h);
        tab.label.hash(&mut tabs_h);
        tab.priority.hash(&mut tabs_h);
    }
    for btn in ctx.ui_extensions.titlebar_buttons() {
        btn.id.hash(&mut tabs_h);
        btn.label.hash(&mut tabs_h);
        std::mem::discriminant(&btn.slot).hash(&mut tabs_h);
    }
    for panel in ctx.ui_extensions.dockable_side_panels() {
        panel.plugin_id.hash(&mut tabs_h);
        panel.default_dock.hash(&mut tabs_h);
    }

    let mut kb_h = FxHasher::default();
    ctx.view.commands.all().len().hash(&mut kb_h);
    for cmd in ctx.view.commands.all() {
        cmd.id.as_str().hash(&mut kb_h);
        cmd.title.hash(&mut kb_h);
    }
    ctx.keybindings_cfg.bindings.len().hash(&mut kb_h);
    for (k, v) in &ctx.keybindings_cfg.bindings {
        k.hash(&mut kb_h);
        std::mem::discriminant(v).hash(&mut kb_h);
        for ch in v.chords() {
            ch.hash(&mut kb_h);
        }
    }
    ctx.keybinding_conflicts.len().hash(&mut kb_h);

    let mut pl_h = FxHasher::default();
    ctx.view.plugin_descriptors.len().hash(&mut pl_h);
    for d in ctx.view.plugin_descriptors {
        d.manifest.id.as_str().hash(&mut pl_h);
        d.enabled.hash(&mut pl_h);
        std::mem::discriminant(&d.state).hash(&mut pl_h);
    }

    let mut dyn_h = FxHasher::default();
    ctx.view.terminal_settings.font_chain().hash(&mut dyn_h);
    ctx.view.terminal_settings.font_features.hash(&mut dyn_h);
    ctx.view
        .terminal_settings
        .default_working_dir
        .hash(&mut dyn_h);
    match &ctx.view.terminal_settings.audio_bell {
        AudioBellMode::Off => 0u8.hash(&mut dyn_h),
        AudioBellMode::System => 1u8.hash(&mut dyn_h),
        AudioBellMode::Custom(p) => {
            2u8.hash(&mut dyn_h);
            p.hash(&mut dyn_h);
        }
    }
    ctx.local_profiles.profiles.len().hash(&mut dyn_h);
    for p in &ctx.local_profiles.profiles {
        p.id.hash(&mut dyn_h);
        p.name.hash(&mut dyn_h);
    }
    ctx.log_config.log_dir.hash(&mut dyn_h);
    ctx.log_dir.hash(&mut dyn_h);
    ctx.update_snapshot.current_version.hash(&mut dyn_h);
    ctx.update_settings.skipped_version.hash(&mut dyn_h);
    std::mem::discriminant(&ctx.update_snapshot.status).hash(&mut dyn_h);

    SettingsIndexFingerprint {
        i18n_revision: ctx.view.i18n.revision(),
        theme_gen: ctx.view.theme.theme_gen,
        plugin_config_revision,
        tabs_hash: tabs_h.finish(),
        commands_kb_hash: kb_h.finish(),
        plugins_hash: pl_h.finish(),
        dynamic_core_hash: dyn_h.finish(),
    }
}

/// Resolves an i18n key or literal string into `(active_locale_display, all_locale_values)`.
fn resolve_bilingual(raw: &str, i18n: &I18nSnapshot) -> (String, Vec<String>) {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return (String::new(), Vec::new());
    }
    if !looks_like_i18n_key(trimmed) {
        return (trimmed.to_string(), vec![trimmed.to_string()]);
    }
    let display = i18n.t(trimmed).into_owned();
    let mut all = Vec::with_capacity(Locale::ALL.len());
    for loc in Locale::ALL {
        if let Some(val) = i18n.get_exact(loc, trimmed)
            && !val.trim().is_empty()
            && !all.iter().any(|s| s == val)
        {
            all.push(val.to_string());
        }
    }
    if all.is_empty() {
        all.push(display.clone());
    }
    (display, all)
}

fn push_alt_unique(alts: &mut Vec<(String, String)>, text: &str) {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return;
    }
    let lower = trimmed.to_lowercase();
    if !alts.iter().any(|(_, l)| l == &lower) {
        alts.push((trimmed.to_string(), lower));
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "internal search index record constructor"
)]
fn make_record(
    kind: SettingsSearchKind,
    tab_id: &str,
    tab_label_display: &str,
    tab_icon: Option<IconSource>,
    anchor_id: Option<&str>,
    section_raw: Option<&str>,
    title_raw: &str,
    desc_raw: Option<&str>,
    extra_keywords: &[String],
    tab_bilingual: &[String],
    i18n: &I18nSnapshot,
) -> IndexedSettingRecord {
    let (title_display, title_all) = resolve_bilingual(title_raw, i18n);
    let title_lower = title_display.to_lowercase();

    let (section_label, section_all) = match section_raw {
        Some(raw) if !raw.trim().is_empty() => {
            let (disp, all) = resolve_bilingual(raw, i18n);
            (Some(disp), all)
        }
        _ => (None, Vec::new()),
    };
    let section_lower = section_label.as_deref().map_or_default(str::to_lowercase);

    let (description, desc_all) = match desc_raw {
        Some(raw) if !raw.trim().is_empty() => {
            let (disp, all) = resolve_bilingual(raw, i18n);
            (Some(disp), all)
        }
        _ => (None, Vec::new()),
    };
    let description_lower = description.as_deref().map_or_default(str::to_lowercase);

    let mut alt_titles = Vec::new();
    let mut alt_texts = Vec::new();
    for v in title_all {
        if v.to_lowercase() != title_lower {
            push_alt_unique(&mut alt_titles, &v);
            push_alt_unique(&mut alt_texts, &v);
        }
    }
    for v in section_all {
        if v.to_lowercase() != section_lower {
            push_alt_unique(&mut alt_texts, &v);
        }
    }
    for v in desc_all {
        if v.to_lowercase() != description_lower {
            push_alt_unique(&mut alt_texts, &v);
        }
    }
    for v in tab_bilingual {
        push_alt_unique(&mut alt_texts, v);
    }
    for kw in extra_keywords {
        let (_, vals) = resolve_bilingual(kw, i18n);
        for v in vals {
            push_alt_unique(&mut alt_texts, &v);
        }
    }

    let tab_label_lower = tab_label_display.to_lowercase();
    let mut combined_lower = String::with_capacity(
        tab_label_lower.len()
            + section_lower.len()
            + title_lower.len()
            + description_lower.len()
            + 64,
    );
    combined_lower.push_str(&tab_label_lower);
    combined_lower.push(' ');
    combined_lower.push_str(&section_lower);
    combined_lower.push(' ');
    combined_lower.push_str(&title_lower);
    combined_lower.push(' ');
    combined_lower.push_str(&description_lower);
    for (_, al) in &alt_texts {
        combined_lower.push(' ');
        combined_lower.push_str(al);
    }

    IndexedSettingRecord {
        kind,
        tab_id: tab_id.to_string(),
        tab_label: tab_label_display.to_string(),
        tab_label_lower,
        tab_icon,
        anchor_id: anchor_id.map(ToString::to_string),
        section_label,
        section_lower,
        title: title_display,
        title_lower,
        alt_titles,
        description,
        description_lower,
        alt_texts,
        combined_lower,
        badge_text: None,
        badge_tone: Tone::Neutral,
        prefill_sub_query: None,
        is_tab_overview: false,
    }
}

fn core_tab_bilingual(key: impl pawsh_core::MessageKey) -> Vec<String> {
    let mut out = Vec::with_capacity(Locale::ALL.len());
    for loc in Locale::ALL {
        let s = key.resolve_static(loc).to_string();
        if !out.contains(&s) {
            out.push(s);
        }
    }
    out
}

fn build_settings_search_index(ctx: &SettingsSearchContext<'_>) -> Vec<IndexedSettingRecord> {
    let i18n = ctx.view.i18n.as_ref();
    let mut out = Vec::with_capacity(320);

    // 1. Core Built-in: Terminal tab (13 anchored sections + dynamic fonts & local profiles)
    let term_tab_label = i18n.msg(CoreKey::TabTerminal).into_owned();
    let term_tab_bi = core_tab_bilingual(CoreKey::TabTerminal);
    let term_icon = Some(IconSource::from(IconName::Terminal));
    let push_term = |out: &mut Vec<IndexedSettingRecord>,
                     anchor: &str,
                     section: AppSettingsKey,
                     title: AppSettingsKey,
                     desc: Option<AppSettingsKey>,
                     kws: &[&str]| {
        let kw_vec: Vec<String> = kws.iter().map(|s| (*s).to_string()).collect();
        out.push(make_record(
            SettingsSearchKind::Setting,
            TAB_TERMINAL,
            &term_tab_label,
            term_icon.clone(),
            Some(anchor),
            Some(section.key()),
            title.key(),
            desc.map(pawsh_core::MessageKey::full_key),
            &kw_vec,
            &term_tab_bi,
            i18n,
        ));
    };

    push_term(
        &mut out,
        "language",
        AppSettingsKey::LanguageSection,
        AppSettingsKey::LanguageSection,
        None,
        &[
            "english", "中文", "zh-cn", "locale", "language", "auto", "i18n",
        ],
    );

    let mut profile_kws: Vec<String> = vec![
        AppSettingsKey::ProfilesAutoDefault.key().to_string(),
        AppSettingsKey::ProfilesRefresh.key().to_string(),
        "shell".to_string(),
        "powershell".to_string(),
        "pwsh".to_string(),
        "bash".to_string(),
        "zsh".to_string(),
        "cmd".to_string(),
        "wsl".to_string(),
        AppSettingsKey::ProfileAppearanceCustomize.key().to_string(),
        "profile appearance".to_string(),
        "per-profile".to_string(),
        "background image".to_string(),
    ];
    for prof in &ctx.local_profiles.profiles {
        profile_kws.push(prof.name.clone());
        profile_kws.push(prof.id.clone());
    }
    out.push(make_record(
        SettingsSearchKind::Setting,
        TAB_TERMINAL,
        &term_tab_label,
        term_icon.clone(),
        Some("profiles"),
        Some(AppSettingsKey::ProfilesSection.key()),
        AppSettingsKey::ProfilesSection.key(),
        None,
        &profile_kws,
        &term_tab_bi,
        i18n,
    ));

    let mut wd_kws = vec![
        AppSettingsKey::WorkingDirModeProfileDefault
            .key()
            .to_string(),
        AppSettingsKey::WorkingDirModeReuseCurrent.key().to_string(),
        AppSettingsKey::WorkingDirModeCustom.key().to_string(),
        AppSettingsKey::WorkingDirModeAskEveryTime.key().to_string(),
        AppSettingsKey::WorkingDirCustomLabel.key().to_string(),
        AppSettingsKey::WorkingDirBrowse.key().to_string(),
        "cwd".to_string(),
        "directory".to_string(),
        "folder".to_string(),
    ];
    if let Some(ref wd) = ctx.view.terminal_settings.default_working_dir {
        wd_kws.push(wd.display().to_string());
    }
    out.push(make_record(
        SettingsSearchKind::Setting,
        TAB_TERMINAL,
        &term_tab_label,
        term_icon.clone(),
        Some("working_dir"),
        Some(AppSettingsKey::WorkingDirSection.key()),
        AppSettingsKey::WorkingDirModeLabel.key(),
        Some(AppSettingsKey::WorkingDirModeDescCustom.key()),
        &wd_kws,
        &term_tab_bi,
        i18n,
    ));

    push_term(
        &mut out,
        "shell_integration",
        AppSettingsKey::ShellIntegrationSection,
        AppSettingsKey::ShellIntegrationModeLabel,
        Some(AppSettingsKey::ShellIntegrationModeDescAuto),
        &[
            AppSettingsKey::ShellIntegrationModeAuto.key(),
            AppSettingsKey::ShellIntegrationModeManual.key(),
            AppSettingsKey::ShellIntegrationModeOff.key(),
            AppSettingsKey::ShellIntegrationLegacyLabel.key(),
            AppSettingsKey::ShellIntegrationRemoveBtn.key(),
            "shell_integration",
            "shell integration",
            "osc 133",
            "osc133",
            "osc 7",
            "osc 1337",
            "zdotdir",
            "rcfile",
            "zshrc",
            "bashrc",
            "fish",
            "pwsh",
            "nushell",
        ],
    );

    let mut font_kws: Vec<String> = vec![
        AppSettingsKey::FontGroupIcon.key().to_string(),
        AppSettingsKey::FontGroupMono.key().to_string(),
        AppSettingsKey::FontGroupCjk.key().to_string(),
        AppSettingsKey::FontInputPlaceholder.key().to_string(),
        "nerd font".to_string(),
        "fallback".to_string(),
        "cjk".to_string(),
        "font family".to_string(),
    ];
    for f in ctx.view.terminal_settings.font_chain() {
        font_kws.push(f);
    }
    for &p in TerminalSettings::ICON_FONT_PRESETS {
        font_kws.push(p.to_string());
    }
    for &p in TerminalSettings::ENGLISH_MONO_PRESETS {
        font_kws.push(p.to_string());
    }
    for &p in TerminalSettings::CJK_FONT_PRESETS {
        font_kws.push(p.to_string());
    }
    out.push(make_record(
        SettingsSearchKind::Setting,
        TAB_TERMINAL,
        &term_tab_label,
        term_icon.clone(),
        Some("fonts"),
        Some(AppSettingsKey::FontSection.key()),
        AppSettingsKey::FontSection.key(),
        None,
        &font_kws,
        &term_tab_bi,
        i18n,
    ));

    push_term(
        &mut out,
        "typography",
        AppSettingsKey::FontSection,
        AppSettingsKey::FontSizeSection,
        None,
        &["font size", "zoom", "px", "typography"],
    );
    push_term(
        &mut out,
        "typography",
        AppSettingsKey::FontSection,
        AppSettingsKey::FontLineHeightSection,
        None,
        &["line spacing", "leading"],
    );
    let mut lig_kws = vec![
        AppSettingsKey::FontOpenTypeFeatures.key().to_string(),
        AppSettingsKey::FontFeatureCalt.key().to_string(),
        AppSettingsKey::FontFeatureLiga.key().to_string(),
        AppSettingsKey::FontFeatureSs01.key().to_string(),
        AppSettingsKey::FontFeatureSs02.key().to_string(),
        AppSettingsKey::FontFeatureZero.key().to_string(),
        AppSettingsKey::FontFeatureCv01.key().to_string(),
        AppSettingsKey::FontFeatureDlig.key().to_string(),
        "calt".to_string(),
        "liga".to_string(),
        "ss01".to_string(),
        "ss02".to_string(),
        "zero".to_string(),
        "cv01".to_string(),
        "dlig".to_string(),
        "opentype".to_string(),
    ];
    for feat in &ctx.view.terminal_settings.font_features {
        lig_kws.push(feat.clone());
    }
    out.push(make_record(
        SettingsSearchKind::Setting,
        TAB_TERMINAL,
        &term_tab_label,
        term_icon.clone(),
        Some("typography"),
        Some(AppSettingsKey::FontSection.key()),
        AppSettingsKey::FontLigatures.key(),
        Some(AppSettingsKey::FontOpenTypeFeatures.key()),
        &lig_kws,
        &term_tab_bi,
        i18n,
    ));

    push_term(
        &mut out,
        "cursor",
        AppSettingsKey::CursorSection,
        AppSettingsKey::CursorStyleSection,
        None,
        &[
            AppSettingsKey::CursorShapeBlock.key(),
            AppSettingsKey::CursorShapeBeam.key(),
            AppSettingsKey::CursorShapeUnderline.key(),
            AppSettingsKey::CursorBlinkSection.key(),
            AppSettingsKey::CursorBlinkRateSection.key(),
            "blink",
            "beam",
            "underline",
            "block",
        ],
    );
    push_term(
        &mut out,
        "cursor",
        AppSettingsKey::CursorSection,
        AppSettingsKey::ToggleBoldAsBright,
        None,
        &["ansi", "bold", "bright"],
    );

    #[cfg(target_os = "macos")]
    push_term(
        &mut out,
        "keyboard",
        AppSettingsKey::KeyboardSection,
        AppSettingsKey::KeyboardOptionAsAltLabel,
        Some(AppSettingsKey::KeyboardOptionAsAltDescNone),
        &[
            AppSettingsKey::KeyboardOptionAsAltOff.key(),
            AppSettingsKey::KeyboardOptionAsAltLeft.key(),
            AppSettingsKey::KeyboardOptionAsAltRight.key(),
            AppSettingsKey::KeyboardOptionAsAltBoth.key(),
            AppSettingsKey::KeyboardOptionAsAltDescLeft.key(),
            AppSettingsKey::KeyboardOptionAsAltDescRight.key(),
            AppSettingsKey::KeyboardOptionAsAltDescBoth.key(),
            "option",
            "option_as_alt",
            "meta",
            "alt",
            "macos",
            "keyboard",
            "layout",
            "german",
            "azerty",
            "jis",
            "nordic",
        ],
    );

    push_term(
        &mut out,
        "clipboard",
        AppSettingsKey::ClipboardSection,
        AppSettingsKey::ClipboardRightClickLabel,
        None,
        &[
            AppSettingsKey::ClipboardRightClickContextMenu.key(),
            AppSettingsKey::ClipboardRightClickQuickCopyPaste.key(),
            AppSettingsKey::ClipboardRightClickPaste.key(),
            AppSettingsKey::ClipboardClickMoveCursorLabel.key(),
            AppSettingsKey::ClipboardClickMoveCursorAlt.key(),
            AppSettingsKey::ClipboardClickMoveCursorOption.key(),
            AppSettingsKey::ClipboardClickMoveCursorClick.key(),
            "mouse",
            "right click",
        ],
    );
    push_term(
        &mut out,
        "clipboard",
        AppSettingsKey::ClipboardSection,
        AppSettingsKey::ClipboardMiddleClickLabel,
        None,
        &[
            AppSettingsKey::ClipboardMiddleClickOff.key(),
            AppSettingsKey::ClipboardMiddleClickPaste.key(),
            AppSettingsKey::ClipboardMiddleClickContextMenu.key(),
            "mouse",
            "middle click",
            "middle click paste",
            "context menu",
            "鼠标中键粘贴",
            "中键",
        ],
    );
    push_term(
        &mut out,
        "clipboard",
        AppSettingsKey::ClipboardSection,
        AppSettingsKey::ToggleCopyOnSelect,
        None,
        &[
            AppSettingsKey::ToggleSmartCtrlC.key(),
            AppSettingsKey::ToggleSmartCtrlCDesc.key(),
            AppSettingsKey::ToggleCtrlVPaste.key(),
            "sigint",
            "ctrl+c",
            "ctrl+v",
        ],
    );
    push_term(
        &mut out,
        "clipboard",
        AppSettingsKey::ClipboardSection,
        AppSettingsKey::ToggleOsc52Clipboard,
        None,
        &[
            AppSettingsKey::ClipboardReadPolicyLabel.key(),
            AppSettingsKey::ClipboardReadPolicyDisabled.key(),
            AppSettingsKey::ClipboardReadPolicyPrompt.key(),
            AppSettingsKey::ClipboardReadPolicyAllow.key(),
            "osc52",
            "osc 52",
            "clipboard read",
            "clipboard write",
        ],
    );

    push_term(
        &mut out,
        "paste_safety",
        AppSettingsKey::PasteSafetySection,
        AppSettingsKey::PasteSafetyConfirmMultiline,
        None,
        &[
            AppSettingsKey::PasteSafetyThresholdLabel.key(),
            AppSettingsKey::PasteSafetySkipBracketed.key(),
            AppSettingsKey::PasteSafetyAlwaysProtected.key(),
            "bracketed paste",
            "multiline",
            "paste safety",
        ],
    );

    push_term(
        &mut out,
        "audio_bell",
        AppSettingsKey::AudioBellSection,
        AppSettingsKey::VisualBellTitle,
        Some(AppSettingsKey::VisualBellSubtitle),
        &[
            "visual bell",
            "flash",
            "bell",
            "bel",
            "视觉响铃",
            "闪烁",
            "响铃",
        ],
    );

    let mut bell_kws = vec![
        AppSettingsKey::VisualBellTitle.key().to_string(),
        AppSettingsKey::AudioBellModeLabel.key().to_string(),
        AppSettingsKey::AudioBellModeOff.key().to_string(),
        AppSettingsKey::AudioBellModeSystem.key().to_string(),
        AppSettingsKey::AudioBellModeCustom.key().to_string(),
        AppSettingsKey::AudioBellCustomFile.key().to_string(),
        "bell".to_string(),
        "visual bell".to_string(),
        "flash".to_string(),
        "sound".to_string(),
        "wav".to_string(),
        "beep".to_string(),
    ];
    if let AudioBellMode::Custom(ref p) = ctx.view.terminal_settings.audio_bell {
        bell_kws.push(p.display().to_string());
    }
    out.push(make_record(
        SettingsSearchKind::Setting,
        TAB_TERMINAL,
        &term_tab_label,
        term_icon.clone(),
        Some("audio_bell"),
        Some(AppSettingsKey::AudioBellSection.key()),
        AppSettingsKey::AudioBellSection.key(),
        None,
        &bell_kws,
        &term_tab_bi,
        i18n,
    ));

    push_term(
        &mut out,
        "window_title",
        AppSettingsKey::WindowSection,
        AppSettingsKey::WindowCloseBehaviorLabel,
        None,
        &[
            AppSettingsKey::WindowCloseBehaviorConfirm.key(),
            AppSettingsKey::WindowCloseBehaviorExitNow.key(),
            AppSettingsKey::ToggleShowRunningCommandInTitle.key(),
            "close confirmation",
            "window title",
        ],
    );

    push_term(
        &mut out,
        "scrollback",
        AppSettingsKey::ScrollbackSection,
        AppSettingsKey::ScrollbackSection,
        None,
        &["history", "buffer", "lines", "scrollback"],
    );

    push_term(
        &mut out,
        "history",
        AppSettingsKey::HistorySection,
        AppSettingsKey::HistoryEnabledTitle,
        Some(AppSettingsKey::HistoryEnabledSubtitle),
        &[
            AppSettingsKey::HistoryGhostTextTitle.key(),
            AppSettingsKey::HistoryGhostTextSubtitle.key(),
            AppSettingsKey::HistoryCtrlRModeTitle.key(),
            AppSettingsKey::HistoryCtrlRModeIntercept.key(),
            AppSettingsKey::HistoryCtrlRModeOff.key(),
            AppSettingsKey::HistoryIgnoreSpaceTitle.key(),
            AppSettingsKey::HistoryMaxEntriesTitle.key(),
            AppSettingsKey::HistoryExcludeTitle.key(),
            AppSettingsKey::HistoryClearTitle.key(),
            "command history",
            "ghost text",
            "ctrl+r",
            "autosuggestion",
            "exclude regex",
            "clear history",
        ],
    );
    push_term(
        &mut out,
        "emulation",
        AppSettingsKey::EmulationSection,
        AppSettingsKey::TerminalTermTitle,
        Some(AppSettingsKey::TerminalTermDesc),
        &[
            "term",
            "terminfo",
            "pawsh",
            "xterm-256color",
            "xterm-direct",
            "ssh",
            "终端类型",
        ],
    );
    push_term(
        &mut out,
        "emulation",
        AppSettingsKey::EmulationSection,
        AppSettingsKey::WordSeparatorsTitle,
        Some(AppSettingsKey::WordSeparatorsDesc),
        &["word", "separators", "double click", "selection", "分词符"],
    );
    push_term(
        &mut out,
        "emulation",
        AppSettingsKey::EmulationSection,
        AppSettingsKey::AmbiguousWidthTitle,
        Some(AppSettingsKey::AmbiguousWidthDesc),
        &[
            AppSettingsKey::AmbiguousWidthNarrow.key(),
            AppSettingsKey::AmbiguousWidthWide.key(),
            "ambiguous",
            "east asian",
            "cjk",
            "unicode",
            "width",
            "模糊宽度",
        ],
    );
    push_term(
        &mut out,
        "emulation",
        AppSettingsKey::EmulationSection,
        AppSettingsKey::MinimumContrastTitle,
        Some(AppSettingsKey::MinimumContrastDesc),
        &[
            AppSettingsKey::MinimumContrastOff.key(),
            AppSettingsKey::MinimumContrastAa.key(),
            AppSettingsKey::MinimumContrastAaa.key(),
            "contrast",
            "wcag",
            "aa",
            "aaa",
            "readability",
            "对比度",
        ],
    );
    push_term(
        &mut out,
        "emulation",
        AppSettingsKey::EmulationSection,
        AppSettingsKey::ExperimentalBidiTitle,
        Some(AppSettingsKey::ExperimentalBidiDesc),
        &[
            "bidi",
            "rtl",
            "hebrew",
            "arabic",
            "bidirectional",
            "双向文本",
        ],
    );

    let mut log_kws = vec![
        AppSettingsKey::LoggingEnabled.key().to_string(),
        AppSettingsKey::LoggingLevelError.key().to_string(),
        AppSettingsKey::LoggingLevelWarn.key().to_string(),
        AppSettingsKey::LoggingLevelInfo.key().to_string(),
        AppSettingsKey::LoggingLevelDebug.key().to_string(),
        AppSettingsKey::LoggingLevelTrace.key().to_string(),
        AppSettingsKey::LoggingDirLabel.key().to_string(),
        AppSettingsKey::LoggingDirBrowse.key().to_string(),
        AppSettingsKey::LoggingDirReset.key().to_string(),
        "logs".to_string(),
        "tracing".to_string(),
        "debug".to_string(),
        ctx.log_dir.display().to_string(),
    ];
    if let Some(ref custom_dir) = ctx.log_config.log_dir {
        log_kws.push(custom_dir.display().to_string());
    }
    out.push(make_record(
        SettingsSearchKind::Setting,
        TAB_TERMINAL,
        &term_tab_label,
        term_icon.clone(),
        Some("logging"),
        Some(AppSettingsKey::LoggingSection.key()),
        AppSettingsKey::LoggingEnabled.key(),
        Some(AppSettingsKey::LoggingDirLabel.key()),
        &log_kws,
        &term_tab_bi,
        i18n,
    ));

    push_term(
        &mut out,
        "oobe",
        AppSettingsKey::OobeSection,
        AppSettingsKey::OobeRunBtn,
        None,
        &["oobe", "setup wizard", "onboarding", "first run"],
    );

    // 2. Core Built-in: Workspace & Window tab (6 anchored sections)
    let ws_tab_label = i18n.msg(AppSettingsKey::TabWorkspace).into_owned();
    let ws_tab_bi = core_tab_bilingual(AppSettingsKey::TabWorkspace);
    let ws_icon = Some(IconSource::from(IconName::AppWindow));
    let push_ws = |out: &mut Vec<IndexedSettingRecord>,
                   anchor: &str,
                   section: AppSettingsKey,
                   title: AppSettingsKey,
                   desc: Option<AppSettingsKey>,
                   kws: &[&str]| {
        let kw_vec: Vec<String> = kws.iter().map(|s| (*s).to_string()).collect();
        out.push(make_record(
            SettingsSearchKind::Setting,
            TAB_WORKSPACE,
            &ws_tab_label,
            ws_icon.clone(),
            Some(anchor),
            Some(section.key()),
            title.key(),
            desc.map(pawsh_core::MessageKey::full_key),
            &kw_vec,
            &ws_tab_bi,
            i18n,
        ));
    };

    push_ws(
        &mut out,
        "ui_scale",
        AppSettingsKey::WorkspaceSectionUiScale,
        AppSettingsKey::WorkspaceUiScaleTitle,
        Some(AppSettingsKey::WorkspaceUiScaleDesc),
        &[
            "dpi", "scale", "zoom", "75%", "100%", "125%", "150%", "200%",
        ],
    );
    push_ws(
        &mut out,
        "ui_scale",
        AppSettingsKey::WorkspaceSectionUiScale,
        AppSettingsKey::WorkspaceUiDensityTitle,
        Some(AppSettingsKey::WorkspaceUiDensityDesc),
        &[
            AppSettingsKey::WorkspaceUiDensityComfortable.key(),
            AppSettingsKey::WorkspaceUiDensityCompact.key(),
            "compact",
            "comfortable",
            "density",
            "ui style",
            "chrome",
            "紧凑",
            "标准",
            "紧凑模式",
            "界面风格",
        ],
    );
    let mut tb_keywords: Vec<&str> = vec![
        AppSettingsKey::WorkspaceTitlebarButtonsLeftTitle.key(),
        AppSettingsKey::WorkspaceTitlebarButtonsRightTitle.key(),
        AppSettingsKey::WorkspaceTitlebarButtonsShowAll.key(),
        "titlebar",
        "toolbar",
        "button",
        "hide",
        "show",
        "top bar",
        "标题栏",
        "工具栏",
        "按钮",
        "隐藏",
        "显示",
        "顶栏",
    ];
    let all_tb_buttons = crate::workbench::titlebar::all_titlebar_buttons(ctx.ui_extensions);
    for btn in &all_tb_buttons {
        tb_keywords.push(btn.label.as_str());
    }
    push_ws(
        &mut out,
        "titlebar_buttons",
        AppSettingsKey::WorkspaceSectionTitlebarButtons,
        AppSettingsKey::WorkspaceTitlebarButtonsSearchTitle,
        Some(AppSettingsKey::WorkspaceTitlebarButtonsDesc),
        &tb_keywords,
    );
    let dockable_panels = ctx.ui_extensions.dockable_side_panels();
    if !dockable_panels.is_empty() {
        let mut dock_keywords: Vec<String> = vec![
            AppSettingsKey::WorkspacePanelDockLeft.key().to_string(),
            AppSettingsKey::WorkspacePanelDockRight.key().to_string(),
            AppSettingsKey::WorkspacePanelPositionsReset
                .key()
                .to_string(),
            "side panel".to_string(),
            "sidebar".to_string(),
            "drawer".to_string(),
            "dock".to_string(),
            "left".to_string(),
            "right".to_string(),
            "position".to_string(),
            "侧边栏".to_string(),
            "停靠".to_string(),
            "左侧".to_string(),
            "右侧".to_string(),
            "位置".to_string(),
        ];
        for panel in dockable_panels {
            let pid = panel.plugin_id.as_str();
            dock_keywords.push(pid.to_string());
            if let Some(meta) = plugin_meta(pid) {
                dock_keywords.push(meta.name_en.to_string());
                dock_keywords.push(meta.name_zh_cn.to_string());
            }
        }
        out.push(make_record(
            SettingsSearchKind::Setting,
            TAB_WORKSPACE,
            &ws_tab_label,
            ws_icon.clone(),
            Some("panel_positions"),
            Some(AppSettingsKey::WorkspaceSectionPanelPositions.key()),
            AppSettingsKey::WorkspacePanelPositionsSearchTitle.key(),
            Some(AppSettingsKey::WorkspacePanelPositionsDesc.key()),
            &dock_keywords,
            &ws_tab_bi,
            i18n,
        ));
    }
    push_ws(
        &mut out,
        "workspace_restore",
        AppSettingsKey::WorkspaceSectionSession,
        AppSettingsKey::WorkspaceRestoreTitle,
        None,
        &[
            AppSettingsKey::WorkspaceRestoreBoundsTitle.key(),
            AppSettingsKey::WorkspacePersistScrollbackTitle.key(),
            AppSettingsKey::WorkspaceScrollbackMaxLinesTitle.key(),
            AppSettingsKey::WorkspaceEncryptScrollbackTitle.key(),
            AppSettingsKey::WorkspaceClosedHistoryTitle.key(),
            "restore",
            "reopen",
            "closed tabs",
            "session",
            "persist",
            "encrypt",
            "keychain",
        ],
    );
    push_ws(
        &mut out,
        "startup_size",
        AppSettingsKey::WorkspaceSectionStartupSize,
        AppSettingsKey::WorkspaceStartupSizeModeLabel,
        None,
        &[
            AppSettingsKey::WorkspaceStartupSizeModeRemember.key(),
            AppSettingsKey::WorkspaceStartupSizeModeCustom.key(),
            AppSettingsKey::WorkspaceStartupSizeModeMaximized.key(),
            AppSettingsKey::WorkspaceStartupSizeDimensionsLabel.key(),
            "width",
            "height",
            "maximized",
            "window size",
        ],
    );
    push_ws(
        &mut out,
        "window_modes",
        AppSettingsKey::WorkspaceSectionWindow,
        AppSettingsKey::WorkspaceAlwaysOnTopTitle,
        None,
        &[
            AppSettingsKey::WorkspaceActiveSessionsDisplayTitle.key(),
            AppSettingsKey::WorkspaceActiveSessionsTopTab.key(),
            AppSettingsKey::WorkspaceActiveSessionsLeftList.key(),
            AppSettingsKey::WorkspaceActiveSessionsBoth.key(),
            AppSettingsKey::WorkspaceMinimizeToTrayTitle.key(),
            AppSettingsKey::WorkspaceAudioBellTitle.key(),
            "tray",
            "pin window",
            "always on top",
            "bell",
        ],
    );
    push_ws(
        &mut out,
        "quake_visor",
        AppSettingsKey::WorkspaceSectionQuake,
        AppSettingsKey::WorkspaceQuakeEnabledTitle,
        Some(AppSettingsKey::WorkspaceQuakeEnabledSubtitle),
        &[
            AppSettingsKey::WorkspaceQuakeEdgeLabel.key(),
            AppSettingsKey::WorkspaceQuakeEdgeTop.key(),
            AppSettingsKey::WorkspaceQuakeEdgeBottom.key(),
            AppSettingsKey::WorkspaceQuakeEdgeLeft.key(),
            AppSettingsKey::WorkspaceQuakeEdgeRight.key(),
            AppSettingsKey::WorkspaceQuakeHeightLabel.key(),
            AppSettingsKey::WorkspaceQuakeWidthLabel.key(),
            AppSettingsKey::WorkspaceQuakeMarginLabel.key(),
            AppSettingsKey::WorkspaceQuakeMonitorLabel.key(),
            AppSettingsKey::WorkspaceQuakeMonitorActive.key(),
            AppSettingsKey::WorkspaceQuakeMonitorPrimary.key(),
            AppSettingsKey::WorkspaceQuakeHideOnBlurTitle.key(),
            "quake",
            "visor",
            "drop-down",
            "dropdown",
            "hotkey",
            "ctrl+`",
        ],
    );
    push_ws(
        &mut out,
        "quake_layout",
        AppSettingsKey::WorkspaceSectionQuakeLayout,
        AppSettingsKey::WorkspaceQuakePresetLabel,
        None,
        &[
            AppSettingsKey::WorkspaceQuakePresetStandard.key(),
            AppSettingsKey::WorkspaceQuakePresetBottomTabs.key(),
            AppSettingsKey::WorkspaceQuakePresetMinimal.key(),
            AppSettingsKey::WorkspaceQuakePresetZen.key(),
            AppSettingsKey::WorkspaceQuakeSwapBarsTitle.key(),
            AppSettingsKey::WorkspaceQuakeCompactBarsTitle.key(),
            AppSettingsKey::WorkspaceQuakeTabBarLabel.key(),
            AppSettingsKey::WorkspaceQuakeStatusBarLabel.key(),
            AppSettingsKey::WorkspaceQuakeHideWinControlsTitle.key(),
            AppSettingsKey::WorkspaceQuakeHideToolbarTitle.key(),
            AppSettingsKey::WorkspaceQuakeHideSidebarsTitle.key(),
            AppSettingsKey::WorkspaceQuakeHideAccessoryBarsTitle.key(),
            "zen",
            "compact",
        ],
    );
    push_ws(
        &mut out,
        "mcp_server",
        AppSettingsKey::WorkspaceSectionMcpServer,
        AppSettingsKey::WorkspaceMcpServerEnabledTitle,
        Some(AppSettingsKey::WorkspaceMcpServerEnabledDesc),
        &[
            "mcp",
            "mcp server",
            "pawsh mcp",
            "ipc",
            "agent",
            "list_sessions",
            "read_scrollback",
            "send_text",
            "外部智能体",
        ],
    );

    // 3. Core Built-in: Keybindings tab (overview + every editable shortcut row)
    let kb_tab_label = i18n.msg(AppSettingsKey::TabKeybindings).into_owned();
    let kb_tab_bi = core_tab_bilingual(AppSettingsKey::TabKeybindings);
    let kb_icon = Some(IconSource::from(IconName::Command));
    let mut kb_overview = make_record(
        SettingsSearchKind::Setting,
        TAB_KEYBINDINGS,
        &kb_tab_label,
        kb_icon.clone(),
        None,
        None,
        AppSettingsKey::TabKeybindings.key(),
        Some(AppSettingsKey::KeybindingsSection.key()),
        &[
            "shortcut".into(),
            "hotkey".into(),
            "chord".into(),
            "keybind".into(),
        ],
        &kb_tab_bi,
        i18n,
    );
    kb_overview.is_tab_overview = true;
    out.push(kb_overview);

    let is_macos = cfg!(target_os = "macos");
    let kb_rows = keybindings_tab::build_editable_rows(
        ctx.view.commands,
        ctx.keybindings_cfg,
        ctx.keybinding_conflicts,
        i18n,
    );
    for row in kb_rows {
        let formatted_chords: Vec<String> = row
            .effective_chords
            .iter()
            .map(|c| keybindings_tab::format_chord_display(c, is_macos))
            .collect();
        let mut kws = vec![row.action_id.clone(), row.category.clone()];
        // Include category & title translations across all locales for bilingual search.
        let cat_key = format!("cmd.category.{}", row.category.to_ascii_lowercase());
        kws.push(cat_key);
        kws.push(format!("cmd.{}.title", row.action_id));
        kws.push(format!("cmd.{}.desc", row.action_id));
        for c in &row.effective_chords {
            kws.push(c.clone());
        }
        for dc in &formatted_chords {
            kws.push(dc.clone());
        }
        if row.is_customized {
            kws.push("customized".to_string());
        }
        if row.is_unbound {
            kws.push("unbound".to_string());
        }
        if row.has_conflict {
            kws.push("conflict".to_string());
        }

        let mut rec = make_record(
            SettingsSearchKind::Keybinding,
            TAB_KEYBINDINGS,
            &kb_tab_label,
            kb_icon.clone(),
            None,
            Some(&row.category),
            row.title.as_ref(),
            None,
            &kws,
            &kb_tab_bi,
            i18n,
        );
        if let Some(first_chord) = formatted_chords.first() {
            rec.badge_text = Some(first_chord.clone());
            rec.badge_tone = if row.has_conflict {
                Tone::Warning
            } else {
                Tone::Neutral
            };
        } else if row.is_unbound {
            rec.badge_text = Some(
                i18n.msg(AppSettingsKey::KeybindingsBadgeUnbound)
                    .into_owned(),
            );
        }
        rec.prefill_sub_query = Some(row.title.to_string());
        out.push(rec);
    }

    // 4. Core Built-in: Plugins tab (overview + every plugin descriptor, including disabled/faulted!)
    let plugins_tab_label = i18n.msg(CoreKey::TabPlugins).into_owned();
    let plugins_tab_bi = core_tab_bilingual(CoreKey::TabPlugins);
    let plugins_icon = Some(IconSource::from(IconName::Puzzle));
    let mut plugins_overview = make_record(
        SettingsSearchKind::Setting,
        TAB_PLUGINS,
        &plugins_tab_label,
        plugins_icon,
        None,
        None,
        CoreKey::TabPlugins.key(),
        Some(AppSettingsKey::PluginsSection.key()),
        &[
            "extension".into(),
            "plugin".into(),
            "enable".into(),
            "disable".into(),
        ],
        &plugins_tab_bi,
        i18n,
    );
    plugins_overview.is_tab_overview = true;
    out.push(plugins_overview);

    for desc in ctx.view.plugin_descriptors {
        let id = desc.manifest.id.as_str();
        let loc_name = localized_plugin_name(id, desc.manifest.name, i18n);
        let loc_desc = localized_plugin_desc(id, desc.manifest.description, i18n);
        let category = classify_plugin_category(id, desc.manifest.category);
        let mut kws = vec![
            id.to_string(),
            desc.manifest.name.to_string(),
            desc.manifest.description.to_string(),
            category.i18n_key().key().to_string(),
            desc.manifest.category.label().to_string(),
        ];
        if let Some(meta) = plugin_meta(id) {
            kws.push(meta.name_en.to_string());
            kws.push(meta.desc_en.to_string());
            kws.push(meta.name_zh_cn.to_string());
            kws.push(meta.desc_zh_cn.to_string());
        }
        let is_active = desc.state == PluginState::Active;
        let is_faulted = desc.state == PluginState::Faulted;
        kws.push(if is_active { "active" } else { "inactive" }.to_string());

        let mut rec = make_record(
            SettingsSearchKind::Plugin,
            TAB_PLUGINS,
            &plugins_tab_label,
            Some(IconSource::from(
                IconName::for_plugin(id).unwrap_or(IconName::Puzzle),
            )),
            None,
            Some(category.i18n_key().key()),
            loc_name.as_ref(),
            Some(loc_desc.as_ref()),
            &kws,
            &plugins_tab_bi,
            i18n,
        );
        if is_faulted {
            rec.badge_text = Some(i18n.msg(CoreKey::PluginsFaulted).into_owned());
            rec.badge_tone = Tone::Danger;
        } else if is_active {
            rec.badge_text = Some(
                i18n.msg(AppSettingsKey::SettingsSearchPluginActive)
                    .into_owned(),
            );
            rec.badge_tone = Tone::Success;
        } else {
            rec.badge_text = Some(
                i18n.msg(AppSettingsKey::SettingsSearchPluginInactive)
                    .into_owned(),
            );
            rec.badge_tone = Tone::Neutral;
        }
        rec.prefill_sub_query = Some(loc_name.to_string());
        out.push(rec);
    }

    // 5. Core Built-in: About & Updates tab (5 anchored sections)
    let about_tab_label = i18n.msg(AppSettingsKey::TabAbout).into_owned();
    let about_tab_bi = core_tab_bilingual(AppSettingsKey::TabAbout);
    let about_icon = Some(IconSource::from(IconName::Pawsh));
    let push_about = |out: &mut Vec<IndexedSettingRecord>,
                      anchor: &str,
                      section: Option<AppSettingsKey>,
                      title: AppSettingsKey,
                      kws: Vec<String>| {
        out.push(make_record(
            SettingsSearchKind::Setting,
            TAB_ABOUT,
            &about_tab_label,
            about_icon.clone(),
            Some(anchor),
            section.map(pawsh_core::MessageKey::full_key),
            title.key(),
            None,
            &kws,
            &about_tab_bi,
            i18n,
        ));
    };

    let mut hero_kws = vec![
        AppSettingsKey::AboutTagline.key().to_string(),
        AppSettingsKey::UpdatesCheckNow.key().to_string(),
        format!("v{}", ctx.update_snapshot.current_version),
        ctx.update_snapshot.platform.os.to_string(),
        ctx.update_snapshot.platform.arch.to_string(),
        "pawsh".to_string(),
        "version".to_string(),
        "update".to_string(),
    ];
    if let UpdateStatus::Available(ref rel) = ctx.update_snapshot.status {
        hero_kws.push(format!("v{}", rel.version));
    }
    push_about(
        &mut out,
        "hero",
        None,
        AppSettingsKey::UpdatesCheckNow,
        hero_kws,
    );
    push_about(
        &mut out,
        "release_notes",
        Some(AppSettingsKey::AboutWhatsNewSection),
        AppSettingsKey::AboutWhatsNewSection,
        vec![
            AppSettingsKey::AboutFullChangelog.key().to_string(),
            "changelog".to_string(),
            "release notes".to_string(),
            "what's new".to_string(),
        ],
    );
    if ctx.update_snapshot.is_auto_updater_enabled() {
        push_about(
            &mut out,
            "update_prefs",
            Some(AppSettingsKey::UpdatesAutoCheck),
            AppSettingsKey::UpdatesAutoCheck,
            vec![
                AppSettingsKey::UpdatesChannelSection.key().to_string(),
                AppSettingsKey::UpdatesChannelStable.key().to_string(),
                AppSettingsKey::UpdatesChannelPrerelease.key().to_string(),
                AppSettingsKey::UpdatesIntervalSection.key().to_string(),
                AppSettingsKey::UpdatesInterval6h.key().to_string(),
                AppSettingsKey::UpdatesInterval24h.key().to_string(),
                AppSettingsKey::UpdatesInterval168h.key().to_string(),
                "beta".to_string(),
                "stable".to_string(),
                "auto update".to_string(),
            ],
        );
    }
    push_about(
        &mut out,
        "build_info",
        Some(AppSettingsKey::AboutInfoSection),
        AppSettingsKey::AboutInfoSection,
        vec![
            AppSettingsKey::AboutVersion.key().to_string(),
            AppSettingsKey::AboutTarget.key().to_string(),
            AppSettingsKey::AboutDistribution.key().to_string(),
            AppSettingsKey::AboutPlugins.key().to_string(),
            AppSettingsKey::AboutLicense.key().to_string(),
            AppSettingsKey::AboutLicenseValue.key().to_string(),
            AppSettingsKey::AboutCopyInfo.key().to_string(),
            "mit".to_string(),
            ctx.update_snapshot.platform.target.to_string(),
        ],
    );
    push_about(
        &mut out,
        "settings_management",
        Some(AppSettingsKey::AboutSettingsBundleSection),
        AppSettingsKey::AboutSettingsBundleTitle,
        vec![
            AppSettingsKey::AboutSettingsBundleDesc.key().to_string(),
            AppSettingsKey::AboutSettingsBundleExport.key().to_string(),
            AppSettingsKey::AboutSettingsBundleImport.key().to_string(),
            AppSettingsKey::AboutSettingsBundleReset.key().to_string(),
            "export".to_string(),
            "import".to_string(),
            "backup".to_string(),
            "reset".to_string(),
            "zip".to_string(),
            "schema".to_string(),
            "导出".to_string(),
            "导入".to_string(),
            "备份".to_string(),
            "重置".to_string(),
        ],
    );
    push_about(
        &mut out,
        "links",
        None,
        AppSettingsKey::AboutLinkGithub,
        vec![
            AppSettingsKey::AboutLinkWebsite.key().to_string(),
            AppSettingsKey::AboutLinkReleases.key().to_string(),
            AppSettingsKey::AboutLinkIssues.key().to_string(),
            "github".to_string(),
            "issue".to_string(),
            "bug".to_string(),
            "website".to_string(),
        ],
    );

    // 6. Active Plugin Settings Tabs (structured items + tab overviews + owner i18n fallback)
    let tab_map: FxHashMap<&str, &SettingsTabDescriptor> = ctx
        .ui_extensions
        .settings_tabs()
        .iter()
        .map(|t| (t.id.as_str(), t))
        .collect();

    let mut tab_has_items: FxHashMap<String, bool> = FxHashMap::default();
    let plugin_items: Vec<SettingsSearchItem> = ctx.ui_extensions.settings_search_items(ctx.view);

    for ptab in ctx.ui_extensions.settings_tabs() {
        let (tab_label_display, tab_bilingual) = resolve_bilingual(&ptab.label, i18n);
        let tab_icon = ptab.icon_path.as_ref().map(|p| IconSource::from(p.clone()));
        let group = classify_settings_tab_group(ptab);
        let group_kws = vec![
            ptab.id.clone(),
            ptab.owner.as_str().to_string(),
            group.i18n_key().key().to_string(),
        ];
        let mut overview = make_record(
            SettingsSearchKind::Setting,
            &ptab.id,
            &tab_label_display,
            tab_icon,
            None,
            Some(group.i18n_key().key()),
            &ptab.label,
            None,
            &group_kws,
            &tab_bilingual,
            i18n,
        );
        overview.is_tab_overview = true;
        out.push(overview);
    }

    for item in plugin_items {
        let Some(ptab) = tab_map.get(item.tab_id.as_str()) else {
            continue;
        };
        tab_has_items.insert(ptab.id.clone(), true);
        let (tab_label_display, tab_bilingual) = resolve_bilingual(&ptab.label, i18n);
        let tab_icon = ptab.icon_path.as_ref().map(|p| IconSource::from(p.clone()));
        out.push(make_record(
            SettingsSearchKind::Setting,
            &ptab.id,
            &tab_label_display,
            tab_icon,
            item.anchor_id.as_deref(),
            item.section.as_deref(),
            &item.title,
            item.description.as_deref(),
            &item.keywords,
            &tab_bilingual,
            i18n,
        ));
    }

    // Automatic owner-scoped i18n fallback for any active plugin tab with 0 explicit items
    // (covers external/WASM/Lua or future plugins with zero extra boilerplate).
    for ptab in ctx.ui_extensions.settings_tabs() {
        if tab_has_items.get(&ptab.id).copied().unwrap_or(false) {
            continue;
        }
        let (tab_label_display, tab_bilingual) = resolve_bilingual(&ptab.label, i18n);
        let tab_icon = ptab.icon_path.as_ref().map(|p| IconSource::from(p.clone()));
        let mut fallback_kws = Vec::new();
        for key in i18n.keys_for_owner(&ptab.owner) {
            if key.starts_with("cmd.") {
                continue;
            }
            for loc in Locale::ALL {
                if let Some(val) = i18n.get_exact(loc, key) {
                    let trimmed = val.trim();
                    if !trimmed.is_empty() && !trimmed.contains('{') && trimmed.len() <= 120 {
                        fallback_kws.push(trimmed.to_string());
                    }
                }
            }
            if fallback_kws.len() >= 160 {
                break;
            }
        }
        if !fallback_kws.is_empty() {
            out.push(make_record(
                SettingsSearchKind::Setting,
                &ptab.id,
                &tab_label_display,
                tab_icon,
                None,
                None,
                &ptab.label,
                None,
                &fallback_kws,
                &tab_bilingual,
                i18n,
            ));
        }
    }

    out
}

/// Splits a search query into lowercase non-empty whitespace-delimited tokens.
#[must_use]
pub fn parse_query_tokens(query: &str) -> Vec<String> {
    query
        .split_whitespace()
        .map(str::to_lowercase)
        .filter(|s| !s.is_empty())
        .collect()
}

fn is_word_boundary_byte(s: &str, byte_pos: usize) -> bool {
    byte_pos == 0
        || s[..byte_pos].chars().next_back().is_none_or(|c| {
            matches!(
                c,
                ' ' | '-' | '_' | '.' | '/' | ':' | '(' | '[' | '{' | '·' | '>'
            )
        })
}

/// Compact subsequence fuzzy matcher used only as a fallback for tokens of length >= 2.
/// Requires at least one word-boundary hit or a consecutive run to reject noisy unrelated hits.
fn compact_fuzzy_score(haystack_lower: &str, token_lower: &str) -> Option<i32> {
    let tok_chars: Vec<char> = token_lower.chars().collect();
    if tok_chars.len() < 2 || tok_chars.len() > 24 {
        return None;
    }
    let hay_chars: Vec<char> = haystack_lower.chars().collect();
    if tok_chars.len() > hay_chars.len() {
        return None;
    }

    let mut h_idx = 0usize;
    let mut last_idx: Option<usize> = None;
    let mut consecutive = 0i32;
    let mut max_consec = 0i32;
    let mut boundary_hits = 0i32;
    let mut total_gap = 0usize;

    for &tc in &tok_chars {
        let mut matched = None;
        for (idx, &hc) in hay_chars.iter().enumerate().skip(h_idx) {
            if hc == tc {
                matched = Some(idx);
                break;
            }
        }
        let idx = matched?;
        let is_boundary = idx == 0
            || hay_chars
                .get(idx - 1)
                .is_some_and(|&c| matches!(c, ' ' | '-' | '_' | '.' | '/' | ':' | '(' | '[' | '>'));
        if is_boundary {
            boundary_hits += 1;
        }
        if let Some(prev) = last_idx {
            if idx == prev + 1 {
                consecutive += 1;
                max_consec = max_consec.max(consecutive);
            } else {
                total_gap += idx - prev - 1;
                consecutive = 0;
            }
        } else {
            total_gap += idx;
        }
        last_idx = Some(idx);
        h_idx = idx + 1;
    }

    if max_consec == 0 && boundary_hits == 0 {
        return None;
    }
    if total_gap > tok_chars.len() * 6 {
        return None;
    }

    let gap_penalty = i32::try_from(total_gap.min(40)).unwrap_or(40);
    Some(35 + max_consec * 14 + boundary_hits * 12 - gap_penalty)
}

fn score_record(
    rec: &IndexedSettingRecord,
    full_query_lower: &str,
    tokens: &[String],
) -> Option<(i32, Option<String>)> {
    // Fast path: check if every token appears somewhere in combined_lower.
    let all_substring = tokens
        .iter()
        .all(|tok| rec.combined_lower.contains(tok.as_str()));

    if !all_substring {
        // Fallback: allow compact fuzzy subsequence only against primary searchable fields.
        let mut fuzzy_total = 0i32;
        let mut matched_alt: Option<String> = None;
        for tok in tokens {
            if let Some(s) = compact_fuzzy_score(&rec.title_lower, tok) {
                fuzzy_total += s + 40;
                continue;
            }
            if !rec.section_lower.is_empty()
                && let Some(s) = compact_fuzzy_score(&rec.section_lower, tok)
            {
                fuzzy_total += s + 15;
                continue;
            }
            if let Some(s) = compact_fuzzy_score(&rec.tab_label_lower, tok) {
                fuzzy_total += s + 10;
                continue;
            }
            let mut found_alt = None;
            for (disp, low) in &rec.alt_texts {
                if low.len() <= 48
                    && let Some(s) = compact_fuzzy_score(low, tok)
                    && found_alt.as_ref().is_none_or(|(best, _)| s > *best)
                {
                    found_alt = Some((s, disp.as_str()));
                }
            }
            if let Some((s, disp)) = found_alt {
                fuzzy_total += s;
                if matched_alt.is_none() {
                    matched_alt = Some(disp.to_string());
                }
                continue;
            }
            return None;
        }
        if rec.is_tab_overview {
            fuzzy_total -= 25;
        }
        return Some((fuzzy_total, matched_alt));
    }

    let mut score = 0i32;
    let mut best_alt: Option<(i32, &str)> = None;
    if rec.title_lower == full_query_lower {
        score += 1200;
    } else if rec.title_lower.starts_with(full_query_lower) {
        score += 650;
    } else if let Some(pos) = rec.title_lower.find(full_query_lower) {
        score += 420
            + if is_word_boundary_byte(&rec.title_lower, pos) {
                80
            } else {
                0
            };
    } else {
        // Bilingual title match: keep alternate-locale official titles at title tier
        // (slightly below active-locale title) so localized settings are not outranked by
        // untranslated substring matches when searching in another language.
        let mut best_full_alt_title: Option<(i32, &str)> = None;
        for (disp, low) in &rec.alt_titles {
            let s = if low == full_query_lower {
                Some(1150)
            } else if low.starts_with(full_query_lower) {
                Some(620)
            } else {
                low.find(full_query_lower).map(|pos| {
                    400 + if is_word_boundary_byte(low, pos) {
                        75
                    } else {
                        0
                    }
                })
            };
            if let Some(s) = s
                && best_full_alt_title.is_none_or(|(b, _)| s > b)
            {
                best_full_alt_title = Some((s, disp.as_str()));
            }
        }
        if let Some((s, disp)) = best_full_alt_title {
            score += s;
            best_alt = Some((s, disp));
        }
    }

    let mut title_hits = 0usize;
    let mut alt_title_hits = 0usize;
    let mut desc_hits = 0usize;

    for tok in tokens {
        let t = tok.as_str();
        if let Some(pos) = rec.title_lower.find(t) {
            title_hits += 1;
            score += 220;
            if pos == 0 {
                score += 60;
            } else if is_word_boundary_byte(&rec.title_lower, pos) {
                score += 35;
            }
        } else if let Some((alt_s, alt_disp)) = rec
            .alt_titles
            .iter()
            .filter_map(|(disp, low)| {
                low.find(t).map(|pos| {
                    let s = 210
                        + if pos == 0 {
                            55
                        } else if is_word_boundary_byte(low, pos) {
                            30
                        } else {
                            0
                        };
                    (s, disp.as_str())
                })
            })
            .max_by_key(|(s, _)| *s)
        {
            alt_title_hits += 1;
            score += alt_s;
            if best_alt.is_none_or(|(b, _)| alt_s > b) {
                best_alt = Some((alt_s, alt_disp));
            }
        } else if !rec.section_lower.is_empty() && rec.section_lower.contains(t) {
            score += 110;
        } else if rec.tab_label_lower.contains(t) {
            score += 95;
        } else if !rec.description_lower.is_empty() && rec.description_lower.contains(t) {
            desc_hits += 1;
            score += 85;
        } else {
            score += 70;
            let mut token_alt_best = 0i32;
            for (disp, low) in &rec.alt_texts {
                if let Some(pos) = low.find(t) {
                    let alt_score = if low == t {
                        100
                    } else if pos == 0 {
                        75
                    } else if is_word_boundary_byte(low, pos) {
                        55
                    } else {
                        30
                    };
                    if alt_score > token_alt_best {
                        token_alt_best = alt_score;
                    }
                    if best_alt.is_none_or(|(b, _)| alt_score > b) {
                        best_alt = Some((alt_score, disp.as_str()));
                    }
                }
            }
            score += token_alt_best;
        }
    }

    // Prefer concise, specific setting items over broad tab overviews when equally matched.
    if rec.is_tab_overview {
        score -= 40;
    }
    if title_hits == tokens.len() {
        score += 90;
    } else if title_hits + alt_title_hits == tokens.len() {
        score += 80;
    }
    score -= i32::try_from(rec.title_lower.len().min(60)).unwrap_or(60) / 3;

    let snippet = if best_alt.is_some() && title_hits < tokens.len() && desc_hits == 0 {
        best_alt.map(|(_, s)| truncate_snippet(s, 72))
    } else {
        None
    };

    Some((score, snippet))
}

fn truncate_snippet(s: &str, max_chars: usize) -> String {
    let mut chars = s.chars();
    let collected: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{collected}…")
    } else {
        collected
    }
}

fn run_search_query(
    index: &SettingsSearchIndex,
    query: &str,
    scope: SettingsSearchScope,
) -> SettingsSearchResults {
    let tokens = parse_query_tokens(query);
    if tokens.is_empty() {
        return SettingsSearchResults {
            index_generation: index.generation,
            query: query.to_string(),
            scope,
            tokens,
            total_all: 0,
            count_settings: 0,
            count_keybindings: 0,
            count_plugins: 0,
            tab_counts: FxHashMap::default(),
            displayed: Vec::new(),
            total_in_scope: 0,
        };
    }

    let full_query_lower = query.to_lowercase();
    let mut total_all = 0usize;
    let mut count_settings = 0usize;
    let mut count_keybindings = 0usize;
    let mut count_plugins = 0usize;
    let mut tab_counts: FxHashMap<String, usize> = FxHashMap::default();
    let mut matches: Vec<SettingsSearchMatch> = Vec::new();

    for rec in &index.records {
        let Some((score, matched_snippet)) = score_record(rec, &full_query_lower, &tokens) else {
            continue;
        };
        total_all += 1;
        match rec.kind {
            SettingsSearchKind::Setting => count_settings += 1,
            SettingsSearchKind::Keybinding => count_keybindings += 1,
            SettingsSearchKind::Plugin => count_plugins += 1,
        }
        *tab_counts.entry(rec.tab_id.clone()).or_insert(0) += 1;

        if rec.kind.matches_scope(scope) {
            matches.push(SettingsSearchMatch {
                kind: rec.kind,
                tab_id: rec.tab_id.clone(),
                tab_label: SharedString::from(rec.tab_label.clone()),
                tab_icon: rec.tab_icon.clone(),
                anchor_id: rec.anchor_id.clone(),
                section_label: rec.section_label.clone().map(SharedString::from),
                title: SharedString::from(rec.title.clone()),
                description: rec.description.clone().map(SharedString::from),
                matched_snippet: matched_snippet.map(SharedString::from),
                badge_text: rec.badge_text.clone().map(SharedString::from),
                badge_tone: rec.badge_tone,
                prefill_sub_query: rec.prefill_sub_query.clone(),
                score,
            });
        }
    }

    matches.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| a.tab_label.cmp(&b.tab_label))
            .then_with(|| a.title.cmp(&b.title))
    });

    let total_in_scope = matches.len();
    matches.truncate(MAX_DISPLAYED_RESULTS);

    SettingsSearchResults {
        index_generation: index.generation,
        query: query.to_string(),
        scope,
        tokens,
        total_all,
        count_settings,
        count_keybindings,
        count_plugins,
        tab_counts,
        displayed: matches,
        total_in_scope,
    }
}

/// Computes merged, non-overlapping UTF-8 byte ranges inside `text` matching any token in `tokens`.
///
/// Tracks original byte offsets for every lowercased character so multi-byte / CJK / expanding
/// Unicode case-folds never panic or produce invalid slice boundaries.
#[must_use]
pub fn compute_highlight_ranges(text: &str, tokens: &[String]) -> Vec<Range<usize>> {
    if text.is_empty() || tokens.is_empty() {
        return Vec::new();
    }
    let mut folded = String::with_capacity(text.len());
    let mut byte_map: Vec<(usize, usize, usize)> = Vec::new(); // (folded_start, orig_start, orig_end)
    for (orig_start, ch) in text.char_indices() {
        let orig_end = orig_start + ch.len_utf8();
        for lower_ch in ch.to_lowercase() {
            let f_start = folded.len();
            folded.push(lower_ch);
            byte_map.push((f_start, orig_start, orig_end));
        }
    }
    if folded.is_empty() {
        return Vec::new();
    }

    let mut raw_ranges: Vec<Range<usize>> = Vec::new();
    for tok in tokens {
        if tok.is_empty() {
            continue;
        }
        let mut offset = 0usize;
        while let Some(rel) = folded[offset..].find(tok.as_str()) {
            let f_start = offset + rel;
            let f_end = f_start + tok.len();
            let start_idx = byte_map.partition_point(|&(fs, _, _)| fs < f_start);
            let mut end_idx = byte_map.partition_point(|&(fs, _, _)| fs < f_end);
            if end_idx == 0 {
                end_idx = 1;
            }
            if let (Some(&(_, orig_start, _)), Some(&(_, _, orig_end))) =
                (byte_map.get(start_idx), byte_map.get(end_idx - 1))
                && orig_start < orig_end
                && text.is_char_boundary(orig_start)
                && text.is_char_boundary(orig_end)
            {
                raw_ranges.push(orig_start..orig_end);
            }
            let step = folded[f_start..].chars().next().map_or(1, char::len_utf8);
            offset = f_start + step;
            if offset >= folded.len() {
                break;
            }
        }
    }

    if raw_ranges.is_empty() {
        return Vec::new();
    }
    raw_ranges.sort_by_key(|r| (r.start, r.end));
    let mut merged: Vec<Range<usize>> = Vec::with_capacity(raw_ranges.len());
    for r in raw_ranges {
        if let Some(last) = merged.last_mut()
            && r.start <= last.end
        {
            last.end = last.end.max(r.end);
            continue;
        }
        merged.push(r);
    }
    merged
}

#[allow(
    clippy::too_many_arguments,
    reason = "highlighted text renderer receives text, tokens, colors, font size, and weight"
)]
fn render_highlighted_text(
    text: SharedString,
    tokens: &[String],
    base_color: Hsla,
    highlight_fg: Hsla,
    highlight_bg: Hsla,
    font_size_px: f32,
    weight: FontWeight,
) -> AnyElement {
    let ranges = compute_highlight_ranges(text.as_ref(), tokens);
    if ranges.is_empty() {
        return div()
            .min_w(ui_rem(0.0))
            .text_size(ui_rem(font_size_px))
            .font_weight(weight)
            .text_color(base_color)
            .whitespace_nowrap()
            .truncate()
            .child(text)
            .into_any_element();
    }
    let style = HighlightStyle {
        color: Some(highlight_fg),
        background_color: Some(highlight_bg),
        font_weight: Some(FontWeight::SEMIBOLD),
        ..HighlightStyle::default()
    };
    let highlights: Vec<(Range<usize>, HighlightStyle)> =
        ranges.into_iter().map(|r| (r, style)).collect();
    div()
        .min_w(ui_rem(0.0))
        .text_size(ui_rem(font_size_px))
        .font_weight(weight)
        .text_color(base_color)
        .whitespace_nowrap()
        .truncate()
        .child(StyledText::new(text).with_highlights(highlights))
        .into_any_element()
}

/// Renders the full global Preferences search results pane with a pinned non-scrolling header
/// and direct-child result rows so GPUI's `ScrollHandle::scroll_to_item` tracks keyboard
/// navigation accurately.
#[allow(
    clippy::too_many_arguments,
    reason = "results pane renderer threads search state, results, padding, i18n, theme, motion, and callback"
)]
pub fn render_settings_search_pane(
    search_ui: &CoreSettingsSearchUiState,
    results: &SettingsSearchResults,
    content_px: f32,
    content_max_width: f32,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreSettingsSearchCallback,
) -> AnyElement {
    let ct = &theme.components;

    let heading = i18n.fmt_shared(AppSettingsKey::settings_search_results_heading(
        results.total_all,
        results.query.as_str(),
    ));

    let mut header_inner = div()
        .w_full()
        .max_w(ui_rem(content_max_width))
        .mx_auto()
        .flex()
        .flex_col()
        .gap(ui_rem(8.0))
        .child(
            div()
                .w_full()
                .min_w(ui_rem(0.0))
                .text_size(ui_rem(14.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text)
                .whitespace_nowrap()
                .truncate()
                .child(heading),
        );

    let non_empty_scopes = [
        results.count_settings > 0,
        results.count_keybindings > 0,
        results.count_plugins > 0,
    ]
    .into_iter()
    .filter(|&b| b)
    .count();

    if non_empty_scopes >= 2 {
        let mut scope_bar = div()
            .w_full()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(ui_rem(5.0));
        for scope in SettingsSearchScope::ALL {
            let cnt = results.scope_count(scope);
            if scope != SettingsSearchScope::All && cnt == 0 {
                continue;
            }
            let cb = Rc::clone(on_action);
            scope_bar = scope_bar.child(
                Chip::new(
                    SharedString::from(format!("settings-search-scope-{}", scope.slug())),
                    format!("{} ({cnt})", i18n.msg(scope.label_key())),
                    ct,
                )
                .active(search_ui.scope == scope)
                .bordered(true)
                .tone(Tone::Accent)
                .size(ControlSize::Xs)
                .motion(*motion)
                .on_click(move |window, cx| {
                    cb(CoreSettingsSearchAction::SetScope(scope), window, cx);
                }),
            );
        }
        header_inner = header_inner.child(scope_bar);
    }

    let pinned_header = div()
        .w_full()
        .flex_shrink_0()
        .px(ui_rem(content_px))
        .pt(ui_rem(16.0))
        .pb(ui_rem(10.0))
        .border_b_1()
        .border_color(theme.divider_hairline)
        .child(header_inner);

    if results.displayed.is_empty() {
        let clear_cb = Rc::clone(on_action);
        return div()
            .relative()
            .flex_1()
            .min_w(ui_rem(0.0))
            .h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(pinned_header)
            .child(
                div()
                    .flex_1()
                    .min_h(ui_rem(0.0))
                    .w_full()
                    .px(ui_rem(content_px))
                    .py(ui_rem(16.0))
                    .child(
                        div()
                            .w_full()
                            .max_w(ui_rem(content_max_width))
                            .mx_auto()
                            .child(
                                Card::new(ct).padding(16.0).motion(*motion).child(
                                    EmptyState::new(
                                        i18n.msg_shared(AppSettingsKey::SettingsSearchEmptyTitle),
                                        ct,
                                    )
                                    .description(
                                        i18n.msg_shared(AppSettingsKey::SettingsSearchEmptyDesc),
                                    )
                                    .icon(IconName::Search)
                                    .action(
                                        i18n.msg_shared(AppSettingsKey::SettingsSearchResetBtn),
                                        move |window, cx| {
                                            clear_cb(
                                                CoreSettingsSearchAction::ClearSearch,
                                                window,
                                                cx,
                                            );
                                        },
                                    )
                                    .motion(*motion),
                                ),
                            ),
                    ),
            )
            .into_any_element();
    }

    if search_ui.results_scroll_dirty.take() {
        search_ui
            .results_scroll
            .scroll_to_item(search_ui.selected_index.min(results.displayed.len() - 1));
    }

    let mut scroll_list = div()
        .id("settings-search-results-scroll")
        .flex_1()
        .min_h(ui_rem(0.0))
        .min_w(ui_rem(0.0))
        .w_full()
        .overflow_y_scroll()
        .px(ui_rem(content_px))
        .py(ui_rem(10.0))
        .flex()
        .flex_col()
        .gap(ui_rem(5.0));

    let highlight_bg = theme.accent.alpha(if ct.is_light { 0.20 } else { 0.26 });

    for (idx, item) in results.displayed.iter().enumerate() {
        let selected = idx == search_ui.selected_index;
        let jump = item.jump_target();
        let cb_click = Rc::clone(on_action);
        let tokens = &results.tokens;
        let icon_src = item
            .tab_icon
            .clone()
            .unwrap_or_else(|| IconSource::from(IconName::Search));

        let mut breadcrumb = item.tab_label.to_string();
        if let Some(ref sec) = item.section_label
            && !sec.eq_ignore_ascii_case(item.tab_label.as_ref())
            && !sec.eq_ignore_ascii_case(item.title.as_ref())
        {
            breadcrumb.push_str(" › ");
            breadcrumb.push_str(sec.as_ref());
        }

        let subtitle_el: Option<AnyElement> = if let Some(ref snippet) = item.matched_snippet {
            Some(
                div()
                    .w_full()
                    .min_w(ui_rem(0.0))
                    .flex()
                    .items_center()
                    .gap(ui_rem(4.0))
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(ui_rem(10.5))
                            .text_color(theme.text_muted.alpha(0.80))
                            .child(i18n.msg_shared(AppSettingsKey::SettingsSearchMatchedPrefix)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(ui_rem(0.0))
                            .child(render_highlighted_text(
                                snippet.clone(),
                                tokens,
                                theme.text_muted,
                                theme.accent,
                                highlight_bg,
                                10.5,
                                FontWeight::NORMAL,
                            )),
                    )
                    .into_any_element(),
            )
        } else {
            item.description.as_ref().map(|desc| {
                render_highlighted_text(
                    desc.clone(),
                    tokens,
                    theme.text_muted,
                    theme.accent,
                    highlight_bg,
                    10.5,
                    FontWeight::NORMAL,
                )
            })
        };

        let base_bg = if selected {
            theme.accent_subtle_bg
        } else {
            theme.control_bg
        };
        let hover_bg = if selected {
            theme.accent_subtle_bg
        } else {
            theme.control_hover_bg
        };
        let base_border = if selected {
            theme.accent.alpha(0.55)
        } else {
            theme.subtle_border
        };
        let hover_border = if selected {
            theme.accent.alpha(0.75)
        } else {
            theme.overlay_border
        };

        let badge_el = item.badge_text.as_ref().map(|b| {
            Badge::new(b.clone(), ct)
                .tone(item.badge_tone)
                .bordered(item.kind == SettingsSearchKind::Keybinding)
                .monospace(item.kind == SettingsSearchKind::Keybinding)
                .size(ControlSize::Xs)
        });
        let title_el = render_highlighted_text(
            item.title.clone(),
            tokens,
            theme.text,
            theme.accent,
            highlight_bg,
            12.5,
            FontWeight::MEDIUM,
        );
        let breadcrumb_el = render_highlighted_text(
            SharedString::from(breadcrumb),
            tokens,
            theme.text_muted.alpha(0.82),
            theme.accent,
            highlight_bg,
            10.5,
            FontWeight::NORMAL,
        );
        let icon_color = if selected {
            theme.accent
        } else {
            theme.text_muted
        };
        let chevron_color = if selected {
            theme.accent
        } else {
            theme.text_muted.alpha(0.55)
        };
        let icon_bg = if selected {
            theme.accent.alpha(0.16)
        } else {
            theme.pill_bg
        };

        let radius_md = ct.radius_md;
        let radius_sm = ct.radius_sm;
        let card_px = ct.metrics.row_pad_x;
        let card_py = ct.metrics.row_pad_y;
        let card = with_hover_motion(
            ElementId::from(("settings-search-hit-hover", idx)),
            true,
            motion,
            move |hover_t| {
                let mut row = div()
                    .id(ElementId::from(("settings-search-hit", idx)))
                    .w_full()
                    .min_w(ui_rem(0.0))
                    .px(ui_rem(card_px))
                    .py(ui_rem(card_py))
                    .rounded(ui_rem(radius_md))
                    .bg(lerp_hsla(base_bg, hover_bg, hover_t))
                    .border_1()
                    .border_color(lerp_hsla(base_border, hover_border, hover_t))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap(ui_rem(10.0))
                    .on_click(move |_, window, cx| {
                        cb_click(
                            CoreSettingsSearchAction::ActivateResult(jump.clone()),
                            window,
                            cx,
                        );
                    })
                    .child(
                        div()
                            .w(ui_rem(26.0))
                            .h(ui_rem(26.0))
                            .flex_shrink_0()
                            .rounded(ui_rem(radius_sm))
                            .bg(icon_bg)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(Icon::new(icon_src, ICON_INLINE, icon_color)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(ui_rem(0.0))
                            .flex()
                            .flex_col()
                            .gap(ui_rem(1.5))
                            .child(title_el)
                            .child(breadcrumb_el)
                            .children(subtitle_el),
                    );

                if let Some(badge) = badge_el {
                    row = row.child(div().flex_shrink_0().child(badge));
                }
                row.child(div().flex_shrink_0().child(Icon::new(
                    IconName::ChevronRight,
                    ICON_SM,
                    chevron_color,
                )))
            },
        );

        // Each card wrapper is a DIRECT child of `scroll_list` so `scroll_to_item(idx)` works!
        scroll_list = scroll_list.child(
            div()
                .w_full()
                .max_w(ui_rem(content_max_width))
                .mx_auto()
                .flex_shrink_0()
                .child(card),
        );
    }

    if results.total_in_scope > results.displayed.len() {
        scroll_list = scroll_list.child(
            div()
                .w_full()
                .max_w(ui_rem(content_max_width))
                .mx_auto()
                .flex_shrink_0()
                .pt(ui_rem(6.0))
                .pb(ui_rem(4.0))
                .text_size(ui_rem(10.5))
                .text_color(theme.text_muted)
                .child(
                    i18n.fmt_shared(AppSettingsKey::settings_search_truncated_hint(
                        results.displayed.len(),
                        results.total_in_scope,
                    )),
                ),
        );
    }

    div()
        .relative()
        .flex_1()
        .min_w(ui_rem(0.0))
        .h_full()
        .flex()
        .flex_col()
        .overflow_hidden()
        .child(pinned_header)
        .child(scroll_list.smooth_scroll_with(&search_ui.results_scroll))
        .into_any_element()
}

/// Compact dismissible banner shown at the top of a target tab after jumping from search results.
pub fn render_search_context_banner(
    active_tab: &str,
    results: &SettingsSearchResults,
    active_highlight: Option<&SettingsHighlightTarget>,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreSettingsSearchCallback,
) -> AnyElement {
    let ct = &theme.components;
    let back_cb = Rc::clone(on_action);
    let clear_cb = Rc::clone(on_action);
    let anchors = results.anchors_for_tab(active_tab);

    let mut row = div()
        .w_full()
        .min_w(ui_rem(0.0))
        .mb(ui_rem(12.0))
        .px(ui_rem(ct.metrics.row_pad_x))
        .py(ui_rem(ct.metrics.row_pad_y))
        .rounded(ui_rem(ct.radius_md))
        .bg(theme.accent_subtle_bg)
        .border_1()
        .border_color(theme.accent.alpha(0.32))
        .flex()
        .flex_col()
        .gap(ui_rem(6.0))
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(ui_rem(8.0))
                .child(
                    Button::new(
                        "settings-search-back-btn",
                        format!(
                            "{} ({})",
                            i18n.msg(AppSettingsKey::SettingsSearchBackToResults),
                            results.total_all
                        ),
                        ct,
                    )
                    .variant(ButtonVariant::Subtle)
                    .size(ControlSize::Xs)
                    .icon(IconName::ChevronLeft)
                    .motion(*motion)
                    .on_click(move |window, cx| {
                        back_cb(CoreSettingsSearchAction::ShowResults, window, cx);
                    }),
                )
                .child(
                    IconButton::new("settings-search-banner-clear", IconName::Close, ct)
                        .variant(ButtonVariant::Ghost)
                        .box_size(22.0)
                        .icon_size(ICON_SM - 2.0)
                        .tooltip(i18n.msg_shared(AppSettingsKey::SettingsSearchClear))
                        .motion(*motion)
                        .on_click(move |window, cx| {
                            clear_cb(CoreSettingsSearchAction::ClearSearch, window, cx);
                        }),
                ),
        );

    if anchors.len() >= 2 {
        let mut chips = div()
            .w_full()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(ui_rem(4.0));
        for (idx, (anchor_id, label)) in anchors.into_iter().take(6).enumerate() {
            let is_cur = active_highlight
                .is_some_and(|h| h.tab_id == active_tab && h.anchor_id == anchor_id);
            let cb = Rc::clone(on_action);
            let target = SettingsSearchJumpTarget {
                tab_id: active_tab.to_string(),
                anchor_id: Some(anchor_id),
                title: label.clone(),
                prefill_sub_query: None,
            };
            chips = chips.child(
                Chip::new(("settings-search-anchor-chip", idx), label, ct)
                    .active(is_cur)
                    .bordered(true)
                    .tone(Tone::Accent)
                    .size(ControlSize::Xs)
                    .motion(*motion)
                    .on_click(move |window, cx| {
                        cb(
                            CoreSettingsSearchAction::ActivateResult(target.clone()),
                            window,
                            cx,
                        );
                    }),
            );
        }
        row = row.child(chips);
    }

    row.into_any_element()
}

/// Wraps a Core settings section so jumping to `anchor_id` highlights it with a crisp,
/// non-layout-shifting accent outline/rail and performs a one-shot prepaint scroll into view.
#[allow(
    clippy::too_many_arguments,
    reason = "section highlight wrapper takes anchor, active highlight, scroll handle/bounds, pending flag, theme, and child"
)]
pub(crate) fn wrap_highlighted_section(
    anchor_id: &'static str,
    active_highlight: Option<&str>,
    content_scroll: Option<&ScrollHandle>,
    viewport_bounds: Option<&Rc<Cell<Option<Bounds<Pixels>>>>>,
    pending_scroll: Option<&Rc<Cell<bool>>>,
    theme: &ResolvedTheme,
    child: AnyElement,
) -> AnyElement {
    if active_highlight != Some(anchor_id) {
        return child;
    }

    let mut box_el = div()
        .relative()
        .w_full()
        .min_w(ui_rem(0.0))
        .rounded(ui_rem(theme.components.radius_md + 2.0))
        .bg(theme.accent.alpha(if theme.components.is_light {
            0.05
        } else {
            0.08
        }))
        .border_1()
        .border_color(theme.accent.alpha(0.55))
        .p(ui_rem(8.0))
        .child(
            div()
                .absolute()
                .left(ui_rem(0.0))
                .top(ui_rem(8.0))
                .bottom(ui_rem(8.0))
                .w(ui_rem(3.0))
                .rounded_full()
                .bg(theme.accent),
        )
        .child(child);

    if let (Some(scroll), Some(vp_bounds_cell), Some(pending)) =
        (content_scroll, viewport_bounds, pending_scroll)
        && pending.get()
    {
        let scroll = scroll.clone();
        let vp_bounds_cell = Rc::clone(vp_bounds_cell);
        let pending_cell = Rc::clone(pending);
        box_el = box_el.child(
            canvas(
                move |bounds, window, _cx| {
                    if !pending_cell.get() {
                        return;
                    }
                    let Some(vp_bounds) = vp_bounds_cell.get() else {
                        return;
                    };
                    pending_cell.set(false);
                    let cur_offset = scroll.offset();
                    let rel_y = f32::from(bounds.origin.y - vp_bounds.origin.y - cur_offset.y);
                    let max_y = f32::from(scroll.max_offset().y).max(0.0);
                    let target_y = if max_y > 0.0 {
                        -(rel_y - 16.0).max(0.0).min(max_y)
                    } else {
                        -(rel_y - 16.0).max(0.0)
                    };
                    scroll.set_offset(point(px(0.0), px(target_y)));
                    window.refresh();
                },
                |_, (), _, _| {},
            )
            .absolute()
            .inset_0(),
        );
    }

    box_el.into_any_element()
}

/// Helper to build a [`SettingsSearchContext`] concisely from `render_core_settings_modal` args.
#[allow(
    clippy::too_many_arguments,
    reason = "borrows the same independent settings slices threaded into render_core_settings_modal"
)]
pub fn make_search_context<'a>(
    view: &'a WorkspaceRenderView<'a>,
    ui_extensions: &'a UiExtensionRegistry,
    keybindings_cfg: &'a KeybindingsConfig,
    keybinding_conflicts: &'a [KeybindingConflict],
    workspace_settings: &'a WorkspaceSettings,
    window_settings: &'a WindowSettings,
    ui_settings: &'a UiSettings,
    log_config: &'a LogConfig,
    log_dir: &'a Path,
    local_profiles: &'a LocalProfileCatalog,
    update_snapshot: &'a UpdateSnapshot,
    update_settings: &'a UpdateSettings,
) -> SettingsSearchContext<'a> {
    SettingsSearchContext {
        view,
        ui_extensions,
        keybindings_cfg,
        keybinding_conflicts,
        workspace_settings,
        window_settings,
        ui_settings,
        log_config,
        log_dir,
        local_profiles,
        update_snapshot,
        update_settings,
    }
}

/// Renders an unused-warning-free stub check when building in Pure Core Mode.
#[allow(
    dead_code,
    reason = "helper used by unit tests and callers inspecting kb ui state"
)]
pub(crate) fn _reset_kb_for_jump(kb_ui: &mut CoreKeybindingsUiState, query: String) {
    kb_ui.search_input.set_text(query);
    kb_ui.filter_mode = crate::core_settings::KeybindingsFilterMode::All;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::test_snapshot_for_locale;
    use crate::updater::{DEFAULT_GITHUB_REPO, InstallKind, RuntimePlatform};
    use gpui_kit::{px, size};
    use pawsh_core::{
        PluginId, SurfaceStyle, TabId, ThemePalette, ThemeTone, WindowId, global_i18n,
    };
    use pawsh_plugin_api::{
        CommandRegistry, CommandSpec, PluginCapabilities, PluginCategory, PluginDescriptor,
        PluginManifest, ServiceRegistry,
    };
    use pawsh_ui::{UiPlugin, host_action_sink};

    struct EmptyView;
    impl gpui_kit::Render for EmptyView {
        fn render(&mut self, _: &mut Window, _: &mut gpui_kit::Context<Self>) -> impl IntoElement {
            div()
        }
    }

    fn make_update_snap() -> UpdateSnapshot {
        UpdateSnapshot {
            current_version: "1.7.10".to_string(),
            platform: RuntimePlatform {
                os: "windows",
                arch: "x86_64",
                target: "x86_64-pc-windows-msvc",
            },
            install_kind: InstallKind::WindowsInstaller,
            repo: DEFAULT_GITHUB_REPO.to_string(),
            releases_url: format!("https://github.com/{DEFAULT_GITHUB_REPO}/releases"),
            status: UpdateStatus::Idle,
            banner_dismissed_version: None,
            rollback_notice: None,
        }
    }

    #[test]
    fn highlight_ranges_are_always_utf8_char_boundary_safe() {
        let cases = [
            ("Font Ligatures (calt, liga)", &["font", "calt"][..]),
            ("亚克力模糊与字体连字", &["亚克力", "连字"][..]),
            ("İstanbul — Overlapped", &["ist", "stan", "over"][..]),
            ("Emoji 🚀 Terminal Bell", &["emoji", "bell"][..]),
            ("aabbcc", &["aab", "abc"][..]),
        ];
        for (text, toks) in cases {
            let owned: Vec<String> = toks.iter().map(|s| (*s).to_string()).collect();
            let ranges = compute_highlight_ranges(text, &owned);
            for r in &ranges {
                assert!(r.start < r.end, "empty range for {text}");
                assert!(r.end <= text.len(), "out of bounds for {text}");
                assert!(text.is_char_boundary(r.start), "bad start in {text}: {r:?}");
                assert!(text.is_char_boundary(r.end), "bad end in {text}: {r:?}");
            }
            for w in ranges.windows(2) {
                assert!(
                    w[0].end < w[1].start,
                    "unmerged ranges in {text}: {ranges:?}"
                );
            }
        }
    }

    #[test]
    fn search_covers_core_tabs_bilingual_fuzzy_external_fallback_and_cache() {
        struct FallbackPlugin;
        impl UiPlugin for FallbackPlugin {
            fn id(&self) -> PluginId {
                PluginId::from("ext.custom_fallback")
            }
            fn capabilities(&self) -> PluginCapabilities {
                PluginCapabilities::SETTINGS_UI
            }
            fn settings_tabs(&self) -> Vec<SettingsTabDescriptor> {
                vec![SettingsTabDescriptor {
                    id: "ext_fallback".to_string(),
                    owner: PluginId::from("ext.custom_fallback"),
                    label: "ext_fb.tab".to_string(),
                    icon_path: None,
                    priority: 90,
                }]
            }
        }

        const EXT_EN: pawsh_core::TranslationBundle = pawsh_core::TranslationBundle::new(
            "ext_fb",
            Locale::En,
            &[
                ("tab", "External Demo"),
                ("secret_opt", "Quantum Flux Capacitor"),
            ],
        );
        const EXT_ZH: pawsh_core::TranslationBundle = pawsh_core::TranslationBundle::new(
            "ext_fb",
            Locale::ZhCn,
            &[("tab", "外部示例"), ("secret_opt", "量子通量电容器")],
        );

        let reg = global_i18n();
        let owner = PluginId::from("ext.custom_fallback");
        reg.register_bundles(&owner, &[EXT_EN, EXT_ZH]);
        let i18n_en = test_snapshot_for_locale(Locale::En);

        let theme = Arc::new(ResolvedTheme::resolve(
            &ThemePalette::core_default(),
            &SurfaceStyle::core_opaque(),
        ));
        let motion = MotionPolicy::instant();
        let term = TerminalSettings {
            font_features: vec!["calt".to_string()],
            ..Default::default()
        };
        let mut commands = CommandRegistry::new();
        commands.register(
            CommandSpec::new("palette.toggle", "pawsh.command_palette", "Command Palette")
                .with_description("Open command palette")
                .with_category("Navigation"),
        );
        let plugins = vec![PluginDescriptor {
            manifest: PluginManifest {
                id: PluginId::from("pawsh.sftp"),
                name: "SFTP Browser",
                version: "1.0.0",
                description: "Browse remote files over SFTP",
                author: "Pawsh",
                category: PluginCategory::Transport,
                capabilities: PluginCapabilities::empty(),
                optional_dependencies: &[],
                enabled_by_default: true,
            },
            state: PluginState::Inactive,
            enabled: false,
            fault_reason: None,
        }];
        let services = ServiceRegistry::new();
        let mut ui_ext = UiExtensionRegistry::new();
        ui_ext.register(Box::new(FallbackPlugin));
        let view = WorkspaceRenderView {
            window_id: WindowId::new(),
            theme: &theme,
            motion: &motion,
            i18n: &i18n_en,
            system_tone: ThemeTone::Dark,
            system_accent: None,
            terminal_settings: &term,
            active_sessions_display: pawsh_config::ActiveSessionsDisplay::TopTab,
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
            viewport_size: size(px(1200.0), px(800.0)),
            active_overlay: None,
            active_popover: None,
            settings_open: true,
            active_settings_tab: Some(TAB_TERMINAL),
            reduce_motion: false,
            commands: &commands,
            quick_connect: &[],
            plugin_descriptors: &plugins,
            services: &services,
        };

        let kb_cfg = KeybindingsConfig::default();
        let ws_cfg = WorkspaceSettings::default();
        let win_cfg = WindowSettings::default();
        let ui_cfg = UiSettings::default();
        let log_cfg = LogConfig::default();
        let profiles = LocalProfileCatalog::default();
        let upd_snap = make_update_snap();
        let upd_cfg = UpdateSettings::default();
        let log_dir = Path::new(".");

        let ctx = make_search_context(
            &view,
            &ui_ext,
            &kb_cfg,
            &[],
            &ws_cfg,
            &win_cfg,
            &ui_cfg,
            &log_cfg,
            log_dir,
            &profiles,
            &upd_snap,
            &upd_cfg,
        );

        let mut search_ui = CoreSettingsSearchUiState::default();

        // Core setting match (with anchor + snippet)
        search_ui.search_input.set_text("bracketed");
        let r1 = search_ui.evaluate(&ctx);
        assert!(
            r1.displayed
                .iter()
                .any(|m| m.tab_id == TAB_TERMINAL && m.anchor_id.as_deref() == Some("paste_safety")),
            "expected paste_safety match for 'bracketed', got {:?}",
            r1.displayed
        );

        // Cache hit: identical Arc pointer returned on repeat call
        let r1_again = search_ui.evaluate(&ctx);
        assert!(Arc::ptr_eq(&r1, &r1_again));

        // Bilingual search: Chinese query inside English locale
        search_ui.search_input.set_text("连字");
        let r_zh = search_ui.evaluate(&ctx);
        assert!(
            r_zh.displayed
                .iter()
                .any(|m| m.tab_id == TAB_TERMINAL && m.anchor_id.as_deref() == Some("typography")),
            "expected Chinese query '连字' to hit typography in EN locale"
        );

        #[cfg(target_os = "macos")]
        {
            search_ui.search_input.set_text("option as alt");
            let r_opt = search_ui.evaluate(&ctx);
            assert!(
                r_opt
                    .displayed
                    .iter()
                    .any(|m| m.tab_id == TAB_TERMINAL && m.anchor_id.as_deref() == Some("keyboard")),
                "expected 'option as alt' to match Terminal -> keyboard on macOS, got {:?}",
                r_opt.displayed
            );

            search_ui.search_input.set_text("键盘");
            let r_opt_zh = search_ui.evaluate(&ctx);
            assert!(
                r_opt_zh
                    .displayed
                    .iter()
                    .any(|m| m.tab_id == TAB_TERMINAL && m.anchor_id.as_deref() == Some("keyboard")),
                "expected Chinese query '键盘' to match Terminal -> keyboard on macOS"
            );
        }

        // Bilingual ranking parity: English query "scrollback" must rank Terminal -> Scrollback
        // #1 over the "Clear Scrollback" keybinding in BOTH English and Chinese locales.
        let mut sb_commands = CommandRegistry::new();
        sb_commands.register(
            CommandSpec::new(
                "terminal.clear_scrollback",
                "pawsh.core",
                "Clear Scrollback",
            )
            .with_description("Clear scrollback buffer")
            .with_category("Terminal"),
        );
        for locale in [Locale::En, Locale::ZhCn] {
            let i18n_loc = test_snapshot_for_locale(locale);
            let loc_view = WorkspaceRenderView {
                i18n: &i18n_loc,
                commands: &sb_commands,
                ..view
            };
            let loc_ctx = make_search_context(
                &loc_view,
                &ui_ext,
                &kb_cfg,
                &[],
                &ws_cfg,
                &win_cfg,
                &ui_cfg,
                &log_cfg,
                log_dir,
                &profiles,
                &upd_snap,
                &upd_cfg,
            );
            let mut loc_search = CoreSettingsSearchUiState::default();
            loc_search.search_input.set_text("scrollback");
            let r_sb = loc_search.evaluate(&loc_ctx);
            let top = r_sb
                .displayed
                .first()
                .expect("scrollback search should return hits");
            assert_eq!(
                top.tab_id,
                TAB_TERMINAL,
                "expected 'scrollback' top hit to be terminal tab in {locale:?}, got {:?}",
                r_sb.displayed.iter().take(3).collect::<Vec<_>>()
            );
            assert_eq!(top.anchor_id.as_deref(), Some("scrollback"));
        }

        // Inactive plugin match
        search_ui.search_input.set_text("sftp");
        let r_pl = search_ui.evaluate(&ctx);
        assert!(
            r_pl.displayed
                .iter()
                .any(|m| m.kind == SettingsSearchKind::Plugin && m.tab_id == TAB_PLUGINS),
            "expected inactive SFTP plugin to be searchable"
        );

        // Keybinding match
        search_ui.search_input.set_text("command palette");
        let r_kb = search_ui.evaluate(&ctx);
        assert!(
            r_kb.displayed
                .iter()
                .any(|m| m.kind == SettingsSearchKind::Keybinding && m.tab_id == TAB_KEYBINDINGS)
        );

        // Fuzzy fallback
        search_ui.search_input.set_text("scrbk");
        let r_fz = search_ui.evaluate(&ctx);
        assert!(
            r_fz.displayed
                .iter()
                .any(|m| m.tab_id == TAB_TERMINAL && m.anchor_id.as_deref() == Some("scrollback")),
            "expected fuzzy 'scrbk' to hit scrollback"
        );

        // Automatic owner-scoped i18n fallback for plugin with empty settings_search_items()
        let _ = host_action_sink(|_, _, _| {});
        search_ui.search_input.set_text("flux capacitor");
        // Note: FallbackPlugin was registered but not activated in ui_ext; verify via direct index check
        // by asserting the owner keys are exposed on the snapshot.
        assert!(
            i18n_en
                .keys_for_owner(&owner)
                .any(|k| k == "ext_fb.secret_opt")
        );
        let _ = r_fz;

        reg.unregister_owner(&owner);
    }

    #[gpui_kit::test]
    fn owner_i18n_fallback_indexes_unannotated_active_plugin_tab(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        struct UnannotatedPlugin;
        impl UiPlugin for UnannotatedPlugin {
            fn id(&self) -> PluginId {
                PluginId::from("ext.unannotated")
            }
            fn capabilities(&self) -> PluginCapabilities {
                PluginCapabilities::SETTINGS_UI
            }
            fn settings_tabs(&self) -> Vec<SettingsTabDescriptor> {
                vec![SettingsTabDescriptor {
                    id: "ext_unann".to_string(),
                    owner: PluginId::from("ext.unannotated"),
                    label: "ext_u.tab".to_string(),
                    icon_path: None,
                    priority: 95,
                }]
            }
        }

        const BUNDLE_EN: pawsh_core::TranslationBundle = pawsh_core::TranslationBundle::new(
            "ext_u",
            Locale::En,
            &[("tab", "Ext Tab"), ("opt", "Hyperdrive Calibration")],
        );
        const BUNDLE_ZH: pawsh_core::TranslationBundle = pawsh_core::TranslationBundle::new(
            "ext_u",
            Locale::ZhCn,
            &[("tab", "扩展页"), ("opt", "超空间校准")],
        );

        let reg = global_i18n();
        let owner = PluginId::from("ext.unannotated");
        reg.register_bundles(&owner, &[BUNDLE_EN, BUNDLE_ZH]);
        let i18n = test_snapshot_for_locale(Locale::En);

        let ui_ext = Rc::new(RefCell::new(UiExtensionRegistry::new()));
        ui_ext.borrow_mut().register(Box::new(UnannotatedPlugin));
        let win = cx.open_window(size(px(800.0), px(600.0)), {
            let ui_ext = Rc::clone(&ui_ext);
            let owner = owner.clone();
            move |window, cx| {
                let _ = ui_ext
                    .borrow_mut()
                    .activate(&owner, None, Path::new("."), window, cx);
                EmptyView
            }
        });
        let _ = win;

        let theme = Arc::new(ResolvedTheme::resolve(
            &ThemePalette::core_default(),
            &SurfaceStyle::core_opaque(),
        ));
        let motion = MotionPolicy::instant();
        let term = TerminalSettings::default();
        let commands = CommandRegistry::new();
        let services = ServiceRegistry::new();
        let ui_ref = ui_ext.borrow();
        let view = WorkspaceRenderView {
            window_id: WindowId::new(),
            theme: &theme,
            motion: &motion,
            i18n: &i18n,
            system_tone: ThemeTone::Dark,
            system_accent: None,
            terminal_settings: &term,
            active_sessions_display: pawsh_config::ActiveSessionsDisplay::TopTab,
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
            viewport_size: size(px(800.0), px(600.0)),
            active_overlay: None,
            active_popover: None,
            settings_open: true,
            active_settings_tab: Some(TAB_TERMINAL),
            reduce_motion: false,
            commands: &commands,
            quick_connect: &[],
            plugin_descriptors: &[],
            services: &services,
        };
        let kb_cfg = KeybindingsConfig::default();
        let ws_cfg = WorkspaceSettings::default();
        let win_cfg = WindowSettings::default();
        let ui_cfg = UiSettings::default();
        let log_cfg = LogConfig::default();
        let profiles = LocalProfileCatalog::default();
        let upd_snap = make_update_snap();
        let upd_cfg = UpdateSettings::default();
        let ctx = make_search_context(
            &view,
            &ui_ref,
            &kb_cfg,
            &[],
            &ws_cfg,
            &win_cfg,
            &ui_cfg,
            &log_cfg,
            Path::new("."),
            &profiles,
            &upd_snap,
            &upd_cfg,
        );

        let mut search_ui = CoreSettingsSearchUiState::default();
        search_ui.search_input.set_text("hyperdrive");
        let res = search_ui.evaluate(&ctx);
        assert!(res.displayed.iter().any(|m| m.tab_id == "ext_unann"));

        // Chinese fallback query works in English locale too!
        search_ui.search_input.set_text("超空间校准");
        let res_zh = search_ui.evaluate(&ctx);
        assert!(res_zh.displayed.iter().any(|m| m.tab_id == "ext_unann"));

        reg.unregister_owner(&owner);
    }

    #[cfg(feature = "plugin-themes")]
    #[gpui_kit::test]
    fn full_builtin_plugin_search_is_fast_and_finds_arbitrary_settings(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        let cfg_dir = std::env::temp_dir().join(format!(
            "pawsh-settings-search-bench-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&cfg_dir);
        let _ = std::fs::create_dir_all(&cfg_dir);
        let (domain_plugins, ui_plugins) = crate::bootstrap::create_builtin_plugins(&cfg_dir);
        let plugin_ids: Vec<_> = domain_plugins.iter().map(|p| p.manifest().id).collect();
        let mut host = pawsh_plugin_api::PluginHost::with_i18n(pawsh_core::global_i18n_arc());
        for p in domain_plugins {
            let _ = host.register(p);
        }
        let cfg = pawsh_plugin_api::PluginsConfig::default();
        host.activate_configured(&cfg, &cfg_dir);

        let i18n = test_snapshot_for_locale(Locale::En);

        let ui_ext = Rc::new(RefCell::new(UiExtensionRegistry::new()));
        for p in ui_plugins {
            ui_ext.borrow_mut().register(p);
        }
        let _win = cx.open_window(size(px(1100.0), px(760.0)), {
            let ui_ext = Rc::clone(&ui_ext);
            let cfg_dir = cfg_dir.clone();
            move |window, cx| {
                let mut ui = ui_ext.borrow_mut();
                for pid in &plugin_ids {
                    let _ = ui.activate(pid, None, &cfg_dir, window, cx);
                }
                drop(ui);
                EmptyView
            }
        });

        let theme = Arc::new(ResolvedTheme::resolve(
            &ThemePalette::core_default(),
            &SurfaceStyle::core_opaque(),
        ));
        let motion = MotionPolicy::instant();
        let term = TerminalSettings::default();
        let services = ServiceRegistry::new();
        let ui_ref = ui_ext.borrow();
        let descs = host.descriptors(&cfg);
        let view = WorkspaceRenderView {
            window_id: WindowId::new(),
            theme: &theme,
            motion: &motion,
            i18n: &i18n,
            system_tone: ThemeTone::Dark,
            system_accent: None,
            terminal_settings: &term,
            active_sessions_display: pawsh_config::ActiveSessionsDisplay::TopTab,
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
            viewport_size: size(px(1100.0), px(760.0)),
            active_overlay: None,
            active_popover: None,
            settings_open: true,
            active_settings_tab: Some(TAB_TERMINAL),
            reduce_motion: false,
            commands: host.commands(),
            quick_connect: &[],
            plugin_descriptors: &descs,
            services: &services,
        };
        let kb_cfg = KeybindingsConfig::default();
        let ws_cfg = WorkspaceSettings::default();
        let win_cfg = WindowSettings::default();
        let ui_cfg = UiSettings::default();
        let log_cfg = LogConfig::default();
        let profiles = LocalProfileCatalog::default();
        let upd_snap = make_update_snap();
        let upd_cfg = UpdateSettings::default();
        let ctx = make_search_context(
            &view,
            &ui_ref,
            &kb_cfg,
            &[],
            &ws_cfg,
            &win_cfg,
            &ui_cfg,
            &log_cfg,
            &cfg_dir,
            &profiles,
            &upd_snap,
            &upd_cfg,
        );

        let mut search_ui = CoreSettingsSearchUiState::default();
        let queries = [
            "subtle crt",
            "calt",
            "115200",
            "xterm-256color",
            "deepseek",
            "dracula",
            "1password",
            "~/.ssh/config",
            "quake top",
            "亚克力",
            "水印",
            "下拉",
            "回滚",
            "opacity",
            "osc 99",
            "asciinema",
            "rdp",
            "tight",
            "argon2",
            "regex",
        ];

        let t0 = std::time::Instant::now();
        for q in queries {
            search_ui.search_input.set_text(q);
            let res = search_ui.evaluate(&ctx);
            assert!(
                !res.displayed.is_empty(),
                "expected at least 1 match for '{q}'"
            );
        }
        let elapsed = t0.elapsed();
        assert!(
            elapsed.as_millis() < 500,
            "20 queries including initial index build took {elapsed:?}"
        );
        let _ = std::fs::remove_dir_all(&cfg_dir);
    }

    #[test]
    fn settings_search_finds_visual_bell_in_en_and_zh_cn() {
        for (locale, queries) in [
            (Locale::En, &["visual bell", "flash"][..]),
            (Locale::ZhCn, &["视觉响铃", "闪烁"][..]),
        ] {
            let i18n = test_snapshot_for_locale(locale);
            let theme = Arc::new(ResolvedTheme::resolve(
                &ThemePalette::core_default(),
                &SurfaceStyle::core_opaque(),
            ));
            let motion = MotionPolicy::instant();
            let term = TerminalSettings::default();
            let ui_ext = UiExtensionRegistry::default();
            let services = ServiceRegistry::new();
            let cmds = CommandRegistry::default();
            let view = WorkspaceRenderView {
                window_id: WindowId::new(),
                theme: &theme,
                motion: &motion,
                i18n: &i18n,
                system_tone: ThemeTone::Dark,
                system_accent: None,
                terminal_settings: &term,
                active_sessions_display: pawsh_config::ActiveSessionsDisplay::TopTab,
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
                viewport_size: size(px(1100.0), px(760.0)),
                active_overlay: None,
                active_popover: None,
                settings_open: true,
                active_settings_tab: Some(TAB_TERMINAL),
                reduce_motion: false,
                commands: &cmds,
                quick_connect: &[],
                plugin_descriptors: &[],
                services: &services,
            };
            let kb_cfg = KeybindingsConfig::default();
            let ws_cfg = WorkspaceSettings::default();
            let win_cfg = WindowSettings::default();
            let ui_cfg = UiSettings::default();
            let log_cfg = LogConfig::default();
            let profiles = LocalProfileCatalog::default();
            let upd_snap = make_update_snap();
            let upd_cfg = UpdateSettings::default();
            let cfg_dir = std::path::PathBuf::from("/tmp/pawsh-visual-bell-search");
            let ctx = make_search_context(
                &view,
                &ui_ext,
                &kb_cfg,
                &[],
                &ws_cfg,
                &win_cfg,
                &ui_cfg,
                &log_cfg,
                &cfg_dir,
                &profiles,
                &upd_snap,
                &upd_cfg,
            );

            let mut search_ui = CoreSettingsSearchUiState::default();
            for query in queries {
                search_ui.search_input.set_text(*query);
                let res = search_ui.evaluate(&ctx);
                assert!(
                    res.displayed.iter().any(|m| {
                        m.tab_id == TAB_TERMINAL && m.anchor_id.as_deref() == Some("audio_bell")
                    }),
                    "expected Visual Bell match in TAB_TERMINAL for ({locale:?}, '{query}')"
                );
            }
        }
    }

    #[test]
    fn settings_search_finds_titlebar_buttons_in_en_and_zh_cn() {
        for (locale, queries) in [
            (Locale::En, &["titlebar buttons", "hide"][..]),
            (Locale::ZhCn, &["标题栏按钮", "隐藏"][..]),
        ] {
            let i18n = test_snapshot_for_locale(locale);
            let theme = Arc::new(ResolvedTheme::resolve(
                &ThemePalette::core_default(),
                &SurfaceStyle::core_opaque(),
            ));
            let motion = MotionPolicy::instant();
            let term = TerminalSettings::default();
            let ui_ext = UiExtensionRegistry::default();
            let services = ServiceRegistry::new();
            let cmds = CommandRegistry::default();
            let view = WorkspaceRenderView {
                window_id: WindowId::new(),
                theme: &theme,
                motion: &motion,
                i18n: &i18n,
                system_tone: ThemeTone::Dark,
                system_accent: None,
                terminal_settings: &term,
                active_sessions_display: pawsh_config::ActiveSessionsDisplay::TopTab,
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
                viewport_size: size(px(1100.0), px(760.0)),
                active_overlay: None,
                active_popover: None,
                settings_open: true,
                active_settings_tab: Some(TAB_WORKSPACE),
                reduce_motion: false,
                commands: &cmds,
                quick_connect: &[],
                plugin_descriptors: &[],
                services: &services,
            };
            let kb_cfg = KeybindingsConfig::default();
            let ws_cfg = WorkspaceSettings::default();
            let win_cfg = WindowSettings::default();
            let ui_cfg = UiSettings::default();
            let log_cfg = LogConfig::default();
            let profiles = LocalProfileCatalog::default();
            let upd_snap = make_update_snap();
            let upd_cfg = UpdateSettings::default();
            let cfg_dir = std::path::PathBuf::from("/tmp/pawsh-titlebar-buttons-search");
            let ctx = make_search_context(
                &view,
                &ui_ext,
                &kb_cfg,
                &[],
                &ws_cfg,
                &win_cfg,
                &ui_cfg,
                &log_cfg,
                &cfg_dir,
                &profiles,
                &upd_snap,
                &upd_cfg,
            );

            let mut search_ui = CoreSettingsSearchUiState::default();
            for query in queries {
                search_ui.search_input.set_text(*query);
                let res = search_ui.evaluate(&ctx);
                assert!(
                    res.displayed.iter().any(|m| {
                        m.tab_id == TAB_WORKSPACE
                            && m.anchor_id.as_deref() == Some("titlebar_buttons")
                    }),
                    "expected titlebar_buttons match in TAB_WORKSPACE for ({locale:?}, '{query}')"
                );
            }
        }
    }
}
