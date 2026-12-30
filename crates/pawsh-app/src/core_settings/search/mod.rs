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

mod catalog_core;
mod catalog_terminal;
mod index;
mod matcher;
mod view;

#[cfg(test)]
mod tests;

pub use matcher::{compute_highlight_ranges, parse_query_tokens};
pub(crate) use view::wrap_highlighted_section;
pub use view::{render_search_context_banner, render_settings_search_pane};

use crate::core_settings::{
    AboutSettingsCategory, CoreKeybindingsUiState, SettingsSubSection, TerminalSettingsCategory,
    WorkspaceSettingsCategory, tab_has_sub_menu,
};
use crate::i18n::AppSettingsKey;
use crate::updater::UpdateSnapshot;
use gpui_kit::{
    App, Bounds, Pixels, ScrollHandle, ScrollStrategy, SharedString, Window, point, px,
};
use index::{build_settings_search_index, compute_index_fingerprint};
use matcher::run_search_query;
use pawsh_components::{IconSource, TextEditState, Tone, VirtualScrollHandle};
use pawsh_config::{
    KeybindingConflict, KeybindingsConfig, LogConfig, SettingsLayoutMode, UiSettings,
    UpdateSettings, WindowSettings, WorkspaceSettings,
};
use pawsh_plugin_api::SettingsSubSectionDescriptor;
use pawsh_term::LocalProfileCatalog;
use pawsh_ui::{UiExtensionRegistry, WorkspaceRenderView};
use rustc_hash::{FxHashMap, FxHashSet};
use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

/// Maximum number of ranked results exposed to the virtualized results list.
pub const MAX_DISPLAYED_RESULTS: usize = 200;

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
    /// Navigates back from a drilled-in Sub-menu topic to its category overview, clearing any
    /// active search highlight and input focus across settings tabs.
    ExitSubSection,
}

pub type CoreSettingsSearchCallback = Rc<dyn Fn(CoreSettingsSearchAction, &mut Window, &mut App)>;

/// Lightweight fingerprint used to memoize [`SettingsSearchIndex`] rebuilds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct SettingsIndexFingerprint {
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
pub(super) struct IndexedSettingRecord {
    pub(super) kind: SettingsSearchKind,
    pub(super) tab_id: String,
    pub(super) tab_label: String,
    pub(super) tab_label_lower: String,
    pub(super) tab_icon: Option<IconSource>,
    pub(super) anchor_id: Option<String>,
    pub(super) section_label: Option<String>,
    pub(super) section_lower: String,
    pub(super) title: String,
    pub(super) title_lower: String,
    /// `(display_text, lowercase_text)` pairs for the record's official localized title in
    /// other locales so bilingual queries (e.g. English query in `zh-CN` UI) rank at title tier
    /// rather than losing to untranslated substring matches.
    pub(super) alt_titles: Vec<(String, String)>,
    pub(super) description: Option<String>,
    pub(super) description_lower: String,
    /// `(display_text, lowercase_text)` pairs for options, keywords, presets, bilingual aliases,
    /// and dynamic values.
    pub(super) alt_texts: Vec<(String, String)>,
    pub(super) combined_lower: String,
    pub(super) badge_text: Option<String>,
    pub(super) badge_tone: Tone,
    pub(super) prefill_sub_query: Option<String>,
    pub(super) is_tab_overview: bool,
}

#[derive(Debug)]
pub(super) struct SettingsSearchIndex {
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
    pub results_scroll: VirtualScrollHandle,
    pub results_scroll_dirty: Cell<bool>,
    pub content_scroll: ScrollHandle,
    pub content_viewport_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub pending_anchor_scroll: Rc<Cell<bool>>,
    pub focused_a11y_node: Option<pawsh_ui::a11y::A11yNodeId>,
    pub(crate) terminal_category: Rc<Cell<TerminalSettingsCategory>>,
    pub(crate) workspace_category: Rc<Cell<WorkspaceSettingsCategory>>,
    pub(crate) about_category: Rc<Cell<AboutSettingsCategory>>,
    pub(crate) active_sub_section: Rc<RefCell<Option<SettingsSubSection>>>,
    pub(crate) collapsed_nav_groups: Rc<RefCell<FxHashSet<u8>>>,
    plugin_config_revision: u64,
    cache: RefCell<SettingsSearchCache>,
}

/// Shared interior-mutable handles for Settings sub-section and scroll navigation so click
/// handlers in `core_settings::mod` and `core_settings::sub_menu` update state consistently.
#[derive(Clone)]
pub(crate) struct SettingsNavCells {
    pub(crate) active_sub_section: Rc<RefCell<Option<SettingsSubSection>>>,
    pub(crate) terminal_category: Rc<Cell<TerminalSettingsCategory>>,
    pub(crate) workspace_category: Rc<Cell<WorkspaceSettingsCategory>>,
    pub(crate) about_category: Rc<Cell<AboutSettingsCategory>>,
    pub(crate) content_scroll: ScrollHandle,
}

impl SettingsNavCells {
    /// Drills into `sub` in Sub-menu mode, synchronizing the underlying category cell and
    /// resetting content scroll to the top.
    pub(crate) fn enter_sub_section(&self, sub: SettingsSubSection) {
        match &sub {
            SettingsSubSection::Terminal(cat) => self.terminal_category.set(*cat),
            SettingsSubSection::Workspace(cat) => self.workspace_category.set(*cat),
            SettingsSubSection::About(cat) => self.about_category.set(*cat),
            SettingsSubSection::Plugins(_) | SettingsSubSection::Plugin { .. } => {}
        }
        *self.active_sub_section.borrow_mut() = Some(sub);
        self.content_scroll.set_offset(point(px(0.0), px(0.0)));
    }

    /// Returns from a drilled-in sub-section back to the category's sub-menu overview.
    pub(crate) fn exit_sub_section(&self) {
        *self.active_sub_section.borrow_mut() = None;
        self.content_scroll.set_offset(point(px(0.0), px(0.0)));
    }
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
            results_scroll: VirtualScrollHandle::new(),
            results_scroll_dirty: Cell::new(false),
            content_scroll: ScrollHandle::new(),
            content_viewport_bounds: Rc::new(Cell::new(None)),
            pending_anchor_scroll: Rc::new(Cell::new(false)),
            focused_a11y_node: None,
            terminal_category: Rc::new(Cell::new(TerminalSettingsCategory::All)),
            workspace_category: Rc::new(Cell::new(WorkspaceSettingsCategory::All)),
            about_category: Rc::new(Cell::new(AboutSettingsCategory::All)),
            active_sub_section: Rc::new(RefCell::new(None)),
            collapsed_nav_groups: Rc::new(RefCell::new(FxHashSet::default())),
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

    /// Clones lightweight navigation handles for interactive UI click callbacks.
    #[must_use]
    pub(crate) fn nav_cells(&self) -> SettingsNavCells {
        SettingsNavCells {
            active_sub_section: Rc::clone(&self.active_sub_section),
            terminal_category: Rc::clone(&self.terminal_category),
            workspace_category: Rc::clone(&self.workspace_category),
            about_category: Rc::clone(&self.about_category),
            content_scroll: self.content_scroll.clone(),
        }
    }

    /// Returns the currently drilled-in sub-section if and only if it belongs to `tab_id`.
    #[inline]
    #[must_use]
    pub fn active_sub_section_for_tab(&self, tab_id: &str) -> Option<SettingsSubSection> {
        self.active_sub_section
            .borrow()
            .clone()
            .filter(|sub| sub.matches_tab(tab_id))
    }

    /// Returns `true` when `tab_id` should currently display its macOS-style sub-menu overview.
    #[inline]
    #[must_use]
    pub fn is_showing_sub_menu_overview(
        &self,
        layout_mode: SettingsLayoutMode,
        tab_id: &str,
    ) -> bool {
        layout_mode.is_sub_menu()
            && tab_has_sub_menu(tab_id)
            && self.active_sub_section_for_tab(tab_id).is_none()
    }

    /// Drills directly into `sub`, keeping per-tab category filters synchronized.
    pub fn enter_sub_section(&self, sub: SettingsSubSection) {
        self.nav_cells().enter_sub_section(sub);
    }

    /// Navigates back up from any drilled-in sub-section to the category's sub-menu overview.
    pub fn exit_sub_section(&self) {
        self.nav_cells().exit_sub_section();
    }

    /// Reconciles active category & sub-section state cleanly when toggling between
    /// [`SettingsLayoutMode::Flat`] and [`SettingsLayoutMode::SubMenu`].
    pub fn reconcile_for_layout_mode_change(
        &mut self,
        active_tab: &str,
        new_mode: SettingsLayoutMode,
    ) {
        match new_mode {
            SettingsLayoutMode::SubMenu => {
                if let Some(ref highlight) = self.highlighted_target
                    && highlight.tab_id == active_tab
                    && let Some(sub) = SettingsSubSection::for_search_target(
                        active_tab,
                        Some(&highlight.anchor_id),
                        false,
                    )
                {
                    self.enter_sub_section(sub);
                    return;
                }
                let preserved = match active_tab {
                    crate::core_settings::TAB_TERMINAL => {
                        SettingsSubSection::terminal(self.terminal_category.get())
                    }
                    crate::core_settings::TAB_WORKSPACE => {
                        SettingsSubSection::workspace(self.workspace_category.get())
                    }
                    crate::core_settings::TAB_ABOUT | crate::core_settings::TAB_UPDATES => {
                        SettingsSubSection::about(self.about_category.get())
                    }
                    _ => None,
                };
                if let Some(sub) = preserved {
                    self.enter_sub_section(sub);
                } else {
                    self.exit_sub_section();
                }
            }
            SettingsLayoutMode::Flat => {
                *self.active_sub_section.borrow_mut() = None;
                if self.highlighted_target.is_none() {
                    self.terminal_category.set(TerminalSettingsCategory::All);
                    self.workspace_category.set(WorkspaceSettingsCategory::All);
                    self.about_category.set(AboutSettingsCategory::All);
                }
                self.content_scroll.set_offset(point(px(0.0), px(0.0)));
            }
        }
    }

    /// Routes an activated Settings Search target into the right category & sub-section for both
    /// [`SettingsLayoutMode::Flat`] and [`SettingsLayoutMode::SubMenu`].
    pub fn route_search_target(
        &mut self,
        tab_id: &str,
        anchor_id: Option<&str>,
        has_sub_query: bool,
        layout_mode: SettingsLayoutMode,
    ) {
        self.route_search_target_with_plugins(tab_id, anchor_id, has_sub_query, layout_mode, &[]);
    }

    /// Variant of [`Self::route_search_target`] that also routes plugin `anchor_id` hits matching
    /// a registered plugin [`SettingsSubSectionDescriptor`] straight into
    /// [`SettingsSubSection::Plugin`].
    pub fn route_search_target_with_plugins(
        &mut self,
        tab_id: &str,
        anchor_id: Option<&str>,
        has_sub_query: bool,
        layout_mode: SettingsLayoutMode,
        plugin_sub_sections: &[SettingsSubSectionDescriptor],
    ) {
        let matched_sub = SettingsSubSection::for_search_target_with_plugins(
            tab_id,
            anchor_id,
            has_sub_query,
            plugin_sub_sections,
        );
        if layout_mode.is_sub_menu() {
            if let Some(sub) = matched_sub {
                self.enter_sub_section(sub);
            } else {
                self.exit_sub_section();
            }
        } else {
            *self.active_sub_section.borrow_mut() = None;
            if let Some(anchor) = anchor_id {
                match tab_id {
                    crate::core_settings::TAB_TERMINAL
                        if !self.terminal_category.get().includes_anchor(anchor) =>
                    {
                        self.terminal_category
                            .set(TerminalSettingsCategory::for_anchor(anchor));
                    }
                    crate::core_settings::TAB_WORKSPACE
                        if !self.workspace_category.get().includes_anchor(anchor) =>
                    {
                        self.workspace_category
                            .set(WorkspaceSettingsCategory::for_anchor(anchor));
                    }
                    crate::core_settings::TAB_ABOUT | crate::core_settings::TAB_UPDATES
                        if !self.about_category.get().includes_anchor(anchor) =>
                    {
                        self.about_category
                            .set(AboutSettingsCategory::for_anchor(anchor));
                    }
                    _ => {}
                }
            }
        }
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
        self.terminal_category.set(TerminalSettingsCategory::All);
        self.workspace_category.set(WorkspaceSettingsCategory::All);
        self.about_category.set(AboutSettingsCategory::All);
        *self.active_sub_section.borrow_mut() = None;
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
        self.results_scroll.scroll_to_top();
        self.results_scroll.scroll_to_item(0, ScrollStrategy::Top);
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
