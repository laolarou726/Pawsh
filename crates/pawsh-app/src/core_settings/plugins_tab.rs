//! Core built-in `Plugins` Manager preferences tab.
//!
//! Always available even when 100% of plugins are disabled so users can inspect every
//! registered plugin, filter by live multi-token search or category, see capability and
//! fault status, toggle individual plugins live without restarting, or switch between
//! Full and Core-Only modes with one click.

use crate::core_settings::plugin_browser::{
    ExternalPluginBrowserState, PluginBrowserAction, PluginsManagerTabMode,
    render_external_plugins_browser, render_plugins_mode_switch,
};
use crate::i18n::{
    AppSettingsKey, PluginDisplayCategory, classify_plugin_category, localized_plugin_desc,
    localized_plugin_name, plugin_meta,
};
use gpui_kit::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ListAlignment, ListState,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, div, px,
};
use pawsh_components::{
    Badge, Banner, Button, ButtonVariant, Card, Chip, ControlSize, Divider, DynamicList,
    EmptyState, SearchInput, SectionHeader, Switch, TextEditState, Tone,
};
use pawsh_core::{CoreKey, I18nSnapshot, Locale};
use pawsh_motion::{MotionPolicy, SmoothScrollExt};
use pawsh_plugin_api::{HostAction, PluginDescriptor, PluginState};
use pawsh_ui::icons::{ICON_INLINE, IconName, render_icon};
use pawsh_ui::theme_runtime::ResolvedTheme;
use pawsh_ui::ui_rem;
use pawsh_ui::{HostActionSink, I18nUiExt};
use rustc_hash::FxHasher;
use std::cell::RefCell;
use std::hash::{Hash, Hasher};
use std::rc::Rc;

/// Flattened row rendered inside the virtualized Built-in Plugins `List`.
#[doc(hidden)]
#[derive(Clone, Debug)]
pub enum PluginVirtualRow {
    GroupHeader {
        cat: PluginDisplayCategory,
        active: usize,
        total: usize,
        is_first: bool,
    },
    Plugin(PluginDescriptor),
}

/// Cached filtered & grouped plugin rows to eliminate per-scroll query matching.
#[doc(hidden)]
#[derive(Clone, Debug)]
pub struct PluginsFilterCache {
    fingerprint: u64,
    structure_hash: u64,
    category_totals: [usize; 4],
    category_match_counts: [usize; 4],
    total_matched: usize,
    visible_count: usize,
    effective_category: Option<PluginDisplayCategory>,
    rows: Rc<[PluginVirtualRow]>,
}

/// Interactive UI state for Preferences -> Plugins owned by `CoreState`.
#[derive(Clone, Debug)]
pub struct CorePluginsUiState {
    pub search_input: TextEditState,
    pub search_focused: bool,
    /// `None` shows all categories; `Some(cat)` filters to a single category.
    pub selected_category: Option<PluginDisplayCategory>,
    /// External Plugins & Plugin Browser state (`P6.1`).
    pub browser: ExternalPluginBrowserState,
    #[doc(hidden)]
    pub list_state: ListState,
    #[doc(hidden)]
    pub list_cache: Rc<RefCell<Option<PluginsFilterCache>>>,
}

impl Default for CorePluginsUiState {
    fn default() -> Self {
        Self {
            search_input: TextEditState::default(),
            search_focused: false,
            selected_category: None,
            browser: ExternalPluginBrowserState::default(),
            list_state: ListState::new(0, ListAlignment::Top, px(220.0)),
            list_cache: Rc::new(RefCell::new(None)),
        }
    }
}

impl CorePluginsUiState {
    /// Clears search and plugin browser input focus and collapses selection; returns `true` if previously focused.
    pub fn clear_input_focus(&mut self) -> bool {
        let mut cleared = false;
        if self.search_focused {
            self.search_focused = false;
            self.search_input.collapse_selection();
            cleared = true;
        }
        if self.browser.clear_input_focus() {
            cleared = true;
        }
        cleared
    }
}

/// Actions emitted by Core's `Plugins` preferences tab.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CorePluginsAction {
    FocusSearch,
    BlurSearch,
    SetSearchSelection {
        anchor: Option<usize>,
        cursor: usize,
    },
    ClearSearch,
    SelectCategory(Option<PluginDisplayCategory>),
    ResetFilters,
    Browser(PluginBrowserAction),
}

/// Callback invoked for interactive search/filter actions inside the `Plugins` tab.
pub type CorePluginsCallback =
    Rc<dyn Fn(CorePluginsAction, &mut gpui_kit::Window, &mut gpui_kit::App)>;

/// Stable zero-allocation hash for plugin IDs used in GPUI tuple `ElementId`s so filtering
/// never swaps spring animation state between different plugin cards.
#[inline]
fn plugin_element_id_hash(plugin_id: &str) -> u64 {
    let mut hasher = FxHasher::default();
    plugin_id.hash(&mut hasher);
    hasher.finish()
}

/// Splits a raw search query into lowercase non-empty whitespace-delimited tokens.
#[must_use]
pub fn parse_search_tokens(query: &str) -> Vec<String> {
    query
        .split_whitespace()
        .map(str::to_lowercase)
        .filter(|s| !s.is_empty())
        .collect()
}

/// Returns `true` when `desc` matches every token in `query_tokens` across localized
/// name/description, bilingual canonical metadata, plugin ID, and category labels.
#[must_use]
pub fn plugin_matches_query(
    desc: &PluginDescriptor,
    query_tokens: &[String],
    i18n: &I18nSnapshot,
) -> bool {
    if query_tokens.is_empty() {
        return true;
    }

    let manifest = &desc.manifest;
    let id = manifest.id.as_str();
    let category = classify_plugin_category(id, manifest.category);

    let localized_name = localized_plugin_name(id, manifest.name, i18n).to_lowercase();
    let localized_desc = localized_plugin_desc(id, manifest.description, i18n).to_lowercase();
    let id_l = id.to_lowercase();
    let manifest_name_l = manifest.name.to_lowercase();
    let manifest_desc_l = manifest.description.to_lowercase();
    let cat_localized_l = i18n.msg(category.i18n_key()).to_lowercase();
    let cat_en_l = category.i18n_key().resolve(Locale::En).to_lowercase();
    let manifest_cat_l = manifest.category.label().to_lowercase();

    let meta = plugin_meta(id);
    let meta_name_en = meta.map(|m| m.name_en.to_lowercase());
    let meta_desc_en = meta.map(|m| m.desc_en.to_lowercase());
    let meta_name_zh = meta.map(|m| m.name_zh_cn.to_lowercase());
    let meta_desc_zh = meta.map(|m| m.desc_zh_cn.to_lowercase());

    query_tokens.iter().all(|tok| {
        let t = tok.as_str();
        localized_name.contains(t)
            || localized_desc.contains(t)
            || id_l.contains(t)
            || manifest_name_l.contains(t)
            || manifest_desc_l.contains(t)
            || cat_localized_l.contains(t)
            || cat_en_l.contains(t)
            || manifest_cat_l.contains(t)
            || meta_name_en.as_deref().is_some_and(|s| s.contains(t))
            || meta_desc_en.as_deref().is_some_and(|s| s.contains(t))
            || meta_name_zh.as_deref().is_some_and(|s| s.contains(t))
            || meta_desc_zh.as_deref().is_some_and(|s| s.contains(t))
    })
}

const fn category_index(cat: PluginDisplayCategory) -> usize {
    match cat {
        PluginDisplayCategory::Appearance => 0,
        PluginDisplayCategory::Productivity => 1,
        PluginDisplayCategory::Remote => 2,
        PluginDisplayCategory::Workspace => 3,
    }
}

fn compute_plugins_cache_fingerprint(
    ui_state: &CorePluginsUiState,
    descriptors: &[PluginDescriptor],
    i18n: &I18nSnapshot,
) -> u64 {
    let mut h = FxHasher::default();
    ui_state.search_input.text().hash(&mut h);
    ui_state.selected_category.map(category_index).hash(&mut h);
    i18n.revision().hash(&mut h);
    descriptors.len().hash(&mut h);
    for d in descriptors {
        d.manifest.id.as_str().hash(&mut h);
        d.enabled.hash(&mut h);
        std::mem::discriminant(&d.state).hash(&mut h);
        d.fault_reason.hash(&mut h);
    }
    h.finish()
}

fn resolve_cached_plugins(
    ui_state: &CorePluginsUiState,
    descriptors: &[PluginDescriptor],
    i18n: &I18nSnapshot,
) -> PluginsFilterCache {
    let fp = compute_plugins_cache_fingerprint(ui_state, descriptors, i18n);
    if let Some(ref cached) = *ui_state.list_cache.borrow()
        && cached.fingerprint == fp
    {
        return cached.clone();
    }

    let query_tokens = parse_search_tokens(ui_state.search_input.text());
    let mut category_totals = [0usize; 4];
    let mut category_matches: [Vec<&PluginDescriptor>; 4] =
        [Vec::new(), Vec::new(), Vec::new(), Vec::new()];

    for desc in descriptors {
        let cat = classify_plugin_category(desc.manifest.id.as_str(), desc.manifest.category);
        let idx = category_index(cat);
        category_totals[idx] += 1;
        if plugin_matches_query(desc, &query_tokens, i18n) {
            category_matches[idx].push(desc);
        }
    }

    let category_match_counts = [
        category_matches[0].len(),
        category_matches[1].len(),
        category_matches[2].len(),
        category_matches[3].len(),
    ];
    let effective_category = ui_state
        .selected_category
        .filter(|&cat| category_totals[category_index(cat)] > 0);
    let total_matched: usize = category_match_counts.iter().sum();
    let visible_count = effective_category.map_or(total_matched, |cat| {
        category_match_counts[category_index(cat)]
    });

    let mut rows = Vec::with_capacity(visible_count + 4);
    let mut sh = FxHasher::default();
    let mut is_first_group = true;
    for cat in PluginDisplayCategory::ALL {
        if let Some(selected) = effective_category
            && selected != cat
        {
            continue;
        }
        let items = &category_matches[category_index(cat)];
        if items.is_empty() {
            continue;
        }
        let cat_active = items
            .iter()
            .filter(|d| d.state == PluginState::Active)
            .count();
        rows.push(PluginVirtualRow::GroupHeader {
            cat,
            active: cat_active,
            total: items.len(),
            is_first: is_first_group,
        });
        is_first_group = false;
        category_index(cat).hash(&mut sh);
        for desc in items {
            desc.manifest.id.as_str().hash(&mut sh);
            desc.fault_reason.is_some().hash(&mut sh);
            rows.push(PluginVirtualRow::Plugin((*desc).clone()));
        }
    }
    let structure_hash = sh.finish();

    let prev_structure = ui_state
        .list_cache
        .borrow()
        .as_ref()
        .map(|c| c.structure_hash);
    if prev_structure != Some(structure_hash) || ui_state.list_state.item_count() != rows.len() {
        ui_state
            .list_state
            .reset_with_uniform_height(rows.len(), px(78.0));
    }

    let next = PluginsFilterCache {
        fingerprint: fp,
        structure_hash,
        category_totals,
        category_match_counts,
        total_matched,
        visible_count,
        effective_category,
        rows: Rc::from(rows),
    };
    *ui_state.list_cache.borrow_mut() = Some(next.clone());
    next
}

/// Renders Core's built-in `Plugins` manager tab inside the Preferences drawer with cached
/// filtering and virtualized `List` scrolling.
#[allow(
    clippy::too_many_arguments,
    reason = "GPUI plugins tab threads independent state, descriptors, theme, and callbacks"
)]
pub fn render_plugins_tab(
    ui_state: &CorePluginsUiState,
    descriptors: &[PluginDescriptor],
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    sink: &HostActionSink,
    on_action: &CorePluginsCallback,
) -> AnyElement {
    render_plugins_tab_with_options(
        ui_state,
        descriptors,
        i18n,
        theme,
        motion,
        sink,
        on_action,
        true,
        None,
    )
}

/// Variant of [`render_plugins_tab`] allowing [`crate::core_settings::SettingsLayoutMode::SubMenu`]
/// drill-down to hide the redundant top Built-in / External mode toggle when already inside a
/// specific sub-section.
#[allow(
    clippy::too_many_arguments,
    reason = "GPUI plugins tab threads independent state, descriptors, theme, callbacks, and layout options"
)]
pub(crate) fn render_plugins_tab_with_options(
    ui_state: &CorePluginsUiState,
    descriptors: &[PluginDescriptor],
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    sink: &HostActionSink,
    on_action: &CorePluginsCallback,
    show_mode_switch: bool,
    forced_mode: Option<PluginsManagerTabMode>,
) -> AnyElement {
    let comp = &theme.components;
    let effective_mode = forced_mode.unwrap_or(ui_state.browser.mode);
    let mode_switch = show_mode_switch.then(|| {
        render_plugins_mode_switch(
            effective_mode,
            ui_state.browser.installed.len(),
            i18n,
            comp,
            *motion,
            on_action,
        )
    });

    if effective_mode == PluginsManagerTabMode::External {
        return div()
            .size_full()
            .min_h(px(0.0))
            .flex()
            .flex_col()
            .gap(ui_rem(10.0))
            .children(mode_switch.map(|sw| div().w_full().flex_shrink_0().child(sw)))
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.0))
                    .w_full()
                    .child(render_external_plugins_browser(
                        &ui_state.browser,
                        cfg!(feature = "external-plugins"),
                        i18n,
                        theme,
                        *motion,
                        on_action,
                    )),
            )
            .into_any_element();
    }

    let total = descriptors.len();
    let active_count = descriptors
        .iter()
        .filter(|d| d.state == PluginState::Active)
        .count();

    if total == 0 {
        return div()
            .id("core-plugins-pure-core-scroll")
            .size_full()
            .min_h(px(0.0))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(ui_rem(10.0))
            .children(mode_switch)
            .child(
                Card::new(comp).padding(14.0).motion(*motion).child(
                    EmptyState::new(i18n.msg_shared(AppSettingsKey::PluginsPureCoreTitle), comp)
                        .description(i18n.msg_shared(AppSettingsKey::PluginsPureCoreDesc))
                        .icon(IconName::Puzzle)
                        .motion(*motion),
                ),
            )
            .smooth_scroll()
            .motion(*motion)
            .into_any_element();
    }

    let cached = resolve_cached_plugins(ui_state, descriptors, i18n);
    let query_non_empty = !ui_state.search_input.text().trim().is_empty();
    let effective_category = cached.effective_category;
    let total_matched = cached.total_matched;
    let visible_count = cached.visible_count;
    let is_filtered = query_non_empty || effective_category.is_some();

    let summary_text = if active_count == 0 {
        i18n.fmt_shared(AppSettingsKey::plugins_summary_core_only(total))
    } else {
        i18n.fmt_shared(AppSettingsKey::plugins_summary_active(active_count, total))
    };

    let result_count = if is_filtered {
        format!("{visible_count}/{total}")
    } else {
        total.to_string()
    };

    let search = render_search_bar(ui_state, result_count, i18n, comp, *motion, on_action);
    let category_chips = render_category_filter_bar(
        effective_category,
        &cached.category_totals,
        &cached.category_match_counts,
        total_matched,
        i18n,
        comp,
        *motion,
        on_action,
    );
    let quick_actions =
        render_quick_actions(descriptors, active_count, total, i18n, comp, *motion, sink);

    let body = if visible_count == 0 {
        let reset_cb = Rc::clone(on_action);
        div()
            .id("core-plugins-empty-scroll")
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .overflow_y_scroll()
            .child(
                Card::new(comp).padding(12.0).motion(*motion).child(
                    EmptyState::new(i18n.msg_shared(AppSettingsKey::PluginsNoMatches), comp)
                        .description(i18n.msg_shared(AppSettingsKey::PluginsNoMatchesDesc))
                        .icon(IconName::Search)
                        .action(
                            i18n.msg_shared(AppSettingsKey::PluginsResetFilters),
                            move |window, cx| reset_cb(CorePluginsAction::ResetFilters, window, cx),
                        )
                        .motion(*motion),
                ),
            )
            .smooth_scroll()
            .motion(*motion)
            .into_any_element()
    } else {
        let rows_rc = cached.rows;
        let i18n_owned = i18n.clone();
        let theme_rc = Rc::new(theme.clone());
        let motion_copy = *motion;
        let sink_owned = sink.clone();
        DynamicList::new("core-plugins-list", rows_rc.len(), move |ix, _w, _cx| {
            let Some(row) = rows_rc.get(ix) else {
                return div().into_any_element();
            };
            match row {
                PluginVirtualRow::GroupHeader {
                    cat,
                    active,
                    total,
                    is_first,
                } => {
                    let pt = if *is_first { 0.0 } else { 8.0 };
                    div()
                        .w_full()
                        .pt(ui_rem(pt))
                        .pb(ui_rem(6.0))
                        .child(
                            SectionHeader::new(
                                i18n_owned.msg_shared(cat.i18n_key()),
                                &theme_rc.components,
                            )
                            .icon(cat.icon())
                            .trailing(
                                i18n_owned.fmt_shared(AppSettingsKey::plugins_group_count(
                                    *active, *total,
                                )),
                            ),
                        )
                        .into_any_element()
                }
                PluginVirtualRow::Plugin(desc) => div()
                    .w_full()
                    .pb(ui_rem(8.0))
                    .child(render_plugin_card(
                        desc,
                        &i18n_owned,
                        &theme_rc,
                        &motion_copy,
                        &sink_owned,
                    ))
                    .into_any_element(),
            }
        })
        .with_state(ui_state.list_state.clone())
        .estimated_item_height(ui_rem(78.0))
        .reset_key(cached.structure_hash)
        .motion(*motion)
        .flex_1()
        .min_h(px(0.0))
        .w_full()
        .into_any_element()
    };

    div()
        .size_full()
        .min_h(px(0.0))
        .flex()
        .flex_col()
        .gap(ui_rem(10.0))
        .child(
            div()
                .w_full()
                .flex_shrink_0()
                .flex()
                .flex_col()
                .gap(ui_rem(10.0))
                .children(mode_switch)
                .child(
                    SectionHeader::new(i18n.msg_shared(AppSettingsKey::PluginsSection), comp)
                        .icon(IconName::Puzzle)
                        .trailing(summary_text),
                )
                .child(search)
                .child(category_chips)
                .child(quick_actions)
                .child(Divider::horizontal(comp)),
        )
        .child(body)
        .into_any_element()
}

fn render_search_bar(
    ui_state: &CorePluginsUiState,
    result_count: String,
    i18n: &I18nSnapshot,
    comp: &pawsh_components::ComponentTheme,
    motion: MotionPolicy,
    on_action: &CorePluginsCallback,
) -> AnyElement {
    let focus_cb = Rc::clone(on_action);
    let sel_cb = Rc::clone(on_action);
    let clear_cb = Rc::clone(on_action);
    SearchInput::new(
        "core-plugins-search",
        ui_state.search_input.text().to_string(),
        IconName::Search,
        comp,
    )
    .state(&ui_state.search_input)
    .placeholder(i18n.msg_shared(AppSettingsKey::PluginsSearchPlaceholder))
    .focused(ui_state.search_focused)
    .size(ControlSize::Md)
    .clear_icon(IconName::Close)
    .clear_tooltip(i18n.msg_shared(AppSettingsKey::PluginsClearSearch))
    .result_count(result_count)
    .motion(motion)
    .on_focus(move |window, cx| focus_cb(CorePluginsAction::FocusSearch, window, cx))
    .on_selection_change(move |anchor, cursor, window, cx| {
        sel_cb(
            CorePluginsAction::SetSearchSelection { anchor, cursor },
            window,
            cx,
        );
    })
    .on_clear(move |window, cx| clear_cb(CorePluginsAction::ClearSearch, window, cx))
    .into_any_element()
}

#[allow(
    clippy::too_many_arguments,
    reason = "filter chip bar receives category totals, match counts, theme, and callback"
)]
fn render_category_filter_bar(
    effective_category: Option<PluginDisplayCategory>,
    category_totals: &[usize; 4],
    category_match_counts: &[usize; 4],
    total_matched: usize,
    i18n: &I18nSnapshot,
    comp: &pawsh_components::ComponentTheme,
    motion: MotionPolicy,
    on_action: &CorePluginsCallback,
) -> AnyElement {
    let all_cb = Rc::clone(on_action);
    let mut bar = div()
        .w_full()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(ui_rem(5.0))
        .child(
            Chip::new(
                "plugins-cat-all",
                format!(
                    "{} ({total_matched})",
                    i18n.msg(AppSettingsKey::PluginsFilterAll)
                ),
                comp,
            )
            .active(effective_category.is_none())
            .bordered(true)
            .tone(Tone::Accent)
            .size(ControlSize::Xs)
            .motion(motion)
            .on_click(move |window, cx| {
                all_cb(CorePluginsAction::SelectCategory(None), window, cx);
            }),
        );

    for cat in PluginDisplayCategory::ALL {
        let idx = category_index(cat);
        if category_totals[idx] == 0 {
            continue;
        }
        let cat_cb = Rc::clone(on_action);
        let match_count = category_match_counts[idx];
        bar = bar.child(
            Chip::new(
                SharedString::from(format!("plugins-cat-{}", cat.slug())),
                format!("{} ({match_count})", i18n.msg(cat.i18n_key())),
                comp,
            )
            .icon(cat.icon())
            .active(effective_category == Some(cat))
            .bordered(true)
            .tone(Tone::Accent)
            .size(ControlSize::Xs)
            .motion(motion)
            .on_click(move |window, cx| {
                cat_cb(CorePluginsAction::SelectCategory(Some(cat)), window, cx);
            }),
        );
    }

    bar.into_any_element()
}

fn render_quick_actions(
    descriptors: &[PluginDescriptor],
    active_count: usize,
    total: usize,
    i18n: &I18nSnapshot,
    comp: &pawsh_components::ComponentTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let all_ids_enable: Vec<_> = descriptors.iter().map(|d| d.manifest.id.clone()).collect();
    let all_ids_disable = all_ids_enable.clone();
    let sink_enable_all = sink.clone();
    let sink_disable_all = sink.clone();

    div()
        .w_full()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(ui_rem(6.0))
        .child(
            Button::new(
                "plugins-enable-all",
                i18n.msg_shared(CoreKey::PluginsEnableAll),
                comp,
            )
            .variant(if active_count < total {
                ButtonVariant::Subtle
            } else {
                ButtonVariant::Secondary
            })
            .size(ControlSize::Sm)
            .icon(IconName::CheckSquare)
            .disabled(active_count == total)
            .motion(motion)
            .on_click(move |window, cx| {
                for id in &all_ids_enable {
                    sink_enable_all(
                        HostAction::SetPluginEnabled {
                            plugin_id: id.clone(),
                            enabled: true,
                        },
                        window,
                        cx,
                    );
                }
            }),
        )
        .child(
            Button::new(
                "plugins-disable-all",
                i18n.msg_shared(CoreKey::PluginsDisableAll),
                comp,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Sm)
            .icon(IconName::Close)
            .disabled(active_count == 0)
            .motion(motion)
            .on_click(move |window, cx| {
                for id in &all_ids_disable {
                    sink_disable_all(
                        HostAction::SetPluginEnabled {
                            plugin_id: id.clone(),
                            enabled: false,
                        },
                        window,
                        cx,
                    );
                }
            }),
        )
        .into_any_element()
}

fn render_plugin_card(
    desc: &PluginDescriptor,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let comp = &theme.components;
    let manifest = &desc.manifest;
    let id_hash = plugin_element_id_hash(manifest.id.as_str());
    let is_active = desc.state == PluginState::Active;
    let is_faulted = desc.state == PluginState::Faulted;

    let status_dot_color = if is_faulted {
        comp.danger
    } else if is_active {
        comp.success
    } else {
        theme.text_muted.alpha(0.45)
    };
    let status_label = is_faulted.then(|| i18n.msg_shared(CoreKey::PluginsFaulted));

    let plugin_id = manifest.id.clone();
    let target_enabled = !desc.enabled;
    let sink_toggle = sink.clone();

    let toggle = Switch::new(("plugin-toggle", id_hash), desc.enabled, comp)
        .size(ControlSize::Sm)
        .motion(*motion)
        .on_toggle(move |window, cx| {
            sink_toggle(
                HostAction::SetPluginEnabled {
                    plugin_id: plugin_id.clone(),
                    enabled: target_enabled,
                },
                window,
                cx,
            );
        });

    let localized_name = localized_plugin_name(manifest.id.as_str(), manifest.name, i18n);
    let localized_desc = localized_plugin_desc(manifest.id.as_str(), manifest.description, i18n);

    let mut title_row = div()
        .flex_1()
        .min_w(ui_rem(0.0))
        .overflow_hidden()
        .flex()
        .items_center()
        .gap(ui_rem(6.0))
        .child(
            div()
                .w(ui_rem(6.0))
                .h(ui_rem(6.0))
                .flex_shrink_0()
                .rounded_full()
                .bg(status_dot_color),
        )
        .child(
            div()
                .min_w(ui_rem(0.0))
                .text_size(ui_rem(12.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(if desc.enabled || is_faulted {
                    theme.text
                } else {
                    theme.text_muted
                })
                .whitespace_nowrap()
                .truncate()
                .child(localized_name),
        )
        .child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_size(ui_rem(10.0))
                .text_color(theme.text_muted.alpha(0.75))
                .child(format!("v{}", manifest.version)),
        );
    if let Some(label) = status_label {
        title_row = title_row.child(
            div().flex_shrink_0().child(
                Badge::new(label, comp)
                    .tone(Tone::Danger)
                    .size(ControlSize::Xs),
            ),
        );
    }

    let plugin_icon = IconName::for_plugin(manifest.id.as_str()).unwrap_or(IconName::Puzzle);
    let (icon_bg, icon_fg, icon_border) = if is_faulted {
        comp.tone_colors(Tone::Danger)
    } else if is_active {
        comp.tone_colors(Tone::Accent)
    } else {
        (
            theme.control_bg,
            theme.text_muted.alpha(0.75),
            theme.divider_hairline,
        )
    };
    let icon_badge = div()
        .w(ui_rem(26.0))
        .h(ui_rem(26.0))
        .mt(ui_rem(1.0))
        .flex_shrink_0()
        .rounded(ui_rem(comp.radius_sm))
        .bg(icon_bg)
        .border_1()
        .border_color(icon_border)
        .flex()
        .items_center()
        .justify_center()
        .child(render_icon(plugin_icon, ICON_INLINE, icon_fg));

    let mut card_body = div().w_full().flex().flex_col().gap(ui_rem(6.0)).child(
        div()
            .w_full()
            .flex()
            .items_start()
            .gap(ui_rem(10.0))
            .child(icon_badge)
            .child(
                div()
                    .flex_1()
                    .min_w(ui_rem(0.0))
                    .flex()
                    .flex_col()
                    .gap(ui_rem(3.0))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(ui_rem(10.0))
                            .child(title_row)
                            .child(div().flex_shrink_0().child(toggle)),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w(ui_rem(0.0))
                            .text_size(ui_rem(11.0))
                            .text_color(if desc.enabled || is_faulted {
                                theme.text_muted
                            } else {
                                theme.text_muted.alpha(0.78)
                            })
                            .child(localized_desc),
                    ),
            ),
    );

    if let Some(reason) = &desc.fault_reason {
        card_body = card_body.child(
            Banner::new(
                ("plugin-fault", id_hash),
                i18n.fmt_shared(AppSettingsKey::plugins_error_prefix(reason)),
                comp,
            )
            .tone(Tone::Danger)
            .motion(*motion),
        );
    }

    Card::new(comp)
        .padding(12.0)
        .tone(if is_faulted {
            Tone::Danger
        } else {
            Tone::Neutral
        })
        .motion(*motion)
        .child(card_body)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::test_snapshot_for_locale;
    use gpui_kit::px;
    use gpui_kit::{AppContext as _, Context, Render, TestAppContext, Window, size};
    use pawsh_core::{PluginId, SurfaceStyle, ThemePalette};
    use pawsh_plugin_api::{PluginCapabilities, PluginCategory, PluginManifest};
    use pawsh_ui::host_action_sink;

    fn sample_descriptor(
        id: &'static str,
        name: &'static str,
        description: &'static str,
        category: PluginCategory,
        state: PluginState,
    ) -> PluginDescriptor {
        PluginDescriptor {
            manifest: PluginManifest {
                id: PluginId::from(id),
                name,
                version: "1.0.0",
                description,
                author: "Pawsh",
                category,
                capabilities: PluginCapabilities::empty(),
                optional_dependencies: &[],
                enabled_by_default: true,
            },
            state,
            enabled: state == PluginState::Active,
            fault_reason: None,
        }
    }

    fn sample_catalog() -> Vec<PluginDescriptor> {
        vec![
            sample_descriptor(
                "pawsh.themes",
                "Themes",
                "Built-in themes",
                PluginCategory::Appearance,
                PluginState::Active,
            ),
            sample_descriptor(
                "pawsh.ai",
                "AI Assistant",
                "Command generation",
                PluginCategory::Utility,
                PluginState::Inactive,
            ),
            sample_descriptor(
                "pawsh.ssh_tunnels",
                "SSH Tunnels",
                "Port forwards",
                PluginCategory::Transport,
                PluginState::Active,
            ),
            sample_descriptor(
                "pawsh.rdp",
                "RDP Remote Desktop",
                "RDP remote desktop sessions",
                PluginCategory::Transport,
                PluginState::Active,
            ),
            sample_descriptor(
                "pawsh.split_panes",
                "Split Panes",
                "Splits",
                PluginCategory::Layout,
                PluginState::Active,
            ),
        ]
    }

    #[test]
    fn plugin_matches_query_supports_multi_token_id_bilingual_and_category_search() {
        let zh = test_snapshot_for_locale(Locale::ZhCn);
        let en = test_snapshot_for_locale(Locale::En);

        let catalog = sample_catalog();
        let themes = &catalog[0];
        let tunnels = &catalog[2];
        let rdp = &catalog[3];
        let splits = &catalog[4];

        // Empty query matches everything.
        assert!(plugin_matches_query(themes, &[], &en));
        // Multi-token match.
        assert!(plugin_matches_query(
            rdp,
            &parse_search_tokens("remote desktop"),
            &en
        ));
        assert!(!plugin_matches_query(
            tunnels,
            &parse_search_tokens("remote desktop"),
            &en
        ));
        // Plugin ID match.
        assert!(plugin_matches_query(
            tunnels,
            &parse_search_tokens("pawsh.ssh_tunnels"),
            &en
        ));
        // Bilingual search: English query in ZH-CN locale and Chinese query in EN locale.
        assert!(plugin_matches_query(
            tunnels,
            &parse_search_tokens("ssh tunnel"),
            &zh
        ));
        assert!(plugin_matches_query(
            themes,
            &parse_search_tokens("主题"),
            &en
        ));
        // Category-name search (English & Chinese).
        assert!(plugin_matches_query(
            splits,
            &parse_search_tokens("workspace"),
            &en
        ));
        assert!(plugin_matches_query(
            themes,
            &parse_search_tokens("外观"),
            &zh
        ));
        // Non-matching query.
        assert!(!plugin_matches_query(
            themes,
            &parse_search_tokens("nonexistent_plugin_xyz"),
            &en
        ));
    }

    #[gpui_kit::test]
    fn plugins_tab_renders_search_categories_and_empty_state_across_locales_and_widths(
        cx: &mut TestAppContext,
    ) {
        struct PluginsTabHarness {
            ui: CorePluginsUiState,
            descriptors: Vec<PluginDescriptor>,
            locale: Locale,
            theme: ResolvedTheme,
            width: f32,
        }

        impl Render for PluginsTabHarness {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
                let i18n = test_snapshot_for_locale(self.locale);
                let motion = MotionPolicy::instant();
                let sink = host_action_sink(|_, _, _| {});
                let on_action: CorePluginsCallback = Rc::new(|_, _, _| {});
                div()
                    .w(px(self.width))
                    .h(px(600.0))
                    .p(px(12.0))
                    .child(render_plugins_tab(
                        &self.ui,
                        &self.descriptors,
                        &i18n,
                        &self.theme,
                        &motion,
                        &sink,
                        &on_action,
                    ))
            }
        }

        let dark =
            ResolvedTheme::resolve(&ThemePalette::core_default(), &SurfaceStyle::core_opaque());
        let light = ResolvedTheme::resolve(
            &ThemePalette::core_light_default(),
            &SurfaceStyle::core_opaque(),
        );
        let descriptors = sample_catalog();

        let states = [
            CorePluginsUiState::default(),
            CorePluginsUiState {
                selected_category: Some(PluginDisplayCategory::Remote),
                ..CorePluginsUiState::default()
            },
            CorePluginsUiState {
                search_input: TextEditState::new("ssh"),
                search_focused: true,
                selected_category: None,
                ..CorePluginsUiState::default()
            },
            CorePluginsUiState {
                search_input: TextEditState::new("no_such_plugin_match"),
                search_focused: false,
                selected_category: None,
                ..CorePluginsUiState::default()
            },
        ];

        for (theme, locale, width) in [(dark, Locale::En, 432.0), (light, Locale::ZhCn, 580.0)] {
            let win = cx.open_window(size(px(640.0), px(640.0)), {
                let descriptors = descriptors.clone();
                move |_, _| PluginsTabHarness {
                    ui: CorePluginsUiState::default(),
                    descriptors,
                    locale,
                    theme,
                    width,
                }
            });
            for state in &states {
                win.update(cx, |v, _, cx| {
                    v.ui = state.clone();
                    cx.notify();
                })
                .unwrap();
                cx.run_until_parked();
                cx.update_window(win.into(), |_, window, cx| {
                    window.draw(cx).clear(cx);
                })
                .unwrap();
            }
        }
    }

    #[test]
    fn plugins_filter_cache_preserves_structure_hash_across_enable_toggle() {
        let en = test_snapshot_for_locale(Locale::En);
        let ui = CorePluginsUiState::default();
        let mut catalog = sample_catalog();

        let first = resolve_cached_plugins(&ui, &catalog, &en);
        let second = resolve_cached_plugins(&ui, &catalog, &en);
        assert!(Rc::ptr_eq(&first.rows, &second.rows));

        // Toggling a plugin's active state refreshes rows WITHOUT changing structure_hash,
        // so the virtualized ListState preserves the user's scroll position!
        catalog[1].state = PluginState::Active;
        catalog[1].enabled = true;
        let toggled = resolve_cached_plugins(&ui, &catalog, &en);
        assert_eq!(first.structure_hash, toggled.structure_hash);
        assert_eq!(first.rows.len(), toggled.rows.len());
    }

    #[gpui_kit::test]
    fn plugins_tab_list_smooth_scrolls_on_balanced_and_snaps_on_low_end(cx: &mut TestAppContext) {
        use gpui_kit::{InputEvent, ScrollDelta, ScrollEvent, point};
        use std::time::Duration;

        struct PluginsScrollHarness {
            ui: CorePluginsUiState,
            descriptors: Vec<PluginDescriptor>,
            theme: ResolvedTheme,
            motion: MotionPolicy,
        }

        impl Render for PluginsScrollHarness {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
                let i18n = test_snapshot_for_locale(Locale::ZhCn);
                let sink = host_action_sink(|_, _, _| {});
                let on_action: CorePluginsCallback = Rc::new(|_, _, _| {});
                div()
                    .w(px(540.0))
                    .h(px(460.0))
                    .p(px(12.0))
                    .child(render_plugins_tab(
                        &self.ui,
                        &self.descriptors,
                        &i18n,
                        &self.theme,
                        &self.motion,
                        &sink,
                        &on_action,
                    ))
            }
        }

        let theme =
            ResolvedTheme::resolve(&ThemePalette::core_default(), &SurfaceStyle::core_opaque());
        // Build enough plugins across categories so the virtualized list clearly overflows 460px.
        let mut descriptors = sample_catalog();
        for idx in 0..16 {
            let id: &'static str = Box::leak(format!("pawsh.test.plugin_{idx}").into_boxed_str());
            let name: &'static str = Box::leak(format!("Test Plugin {idx}").into_boxed_str());
            let desc: &'static str =
                Box::leak(format!("Scrollable test plugin entry #{idx}").into_boxed_str());
            let cat = match idx % 4 {
                0 => PluginCategory::Appearance,
                1 => PluginCategory::Utility,
                2 => PluginCategory::Transport,
                _ => PluginCategory::Layout,
            };
            descriptors.push(sample_descriptor(id, name, desc, cat, PluginState::Active));
        }

        // 1. Balanced policy: discrete wheel glides smoothly across frames, then stops with 0 RAFs.
        let ui = CorePluginsUiState::default();
        let list_state = ui.list_state.clone();
        let win = cx.open_window(size(px(560.0), px(480.0)), {
            let descriptors = descriptors.clone();
            let theme = theme.clone();
            move |_, _| PluginsScrollHarness {
                ui,
                descriptors,
                theme,
                motion: MotionPolicy::balanced(),
            }
        });
        cx.run_until_parked();

        assert!(
            f32::from(list_state.max_offset_for_scrollbar().y) > 100.0,
            "plugins list should be scrollable"
        );
        let vp = list_state.viewport_bounds();
        let hover_pos = point(
            vp.origin.x + vp.size.width * 0.5,
            vp.origin.y + vp.size.height * 0.5,
        );

        cx.update_window(win.into(), |_, window, cx| {
            window.dispatch_event(
                ScrollEvent {
                    position: hover_pos,
                    delta: ScrollDelta::Lines(point(0.0, -4.0)),
                    ..Default::default()
                }
                .to_platform_input(),
                cx,
            );
        })
        .expect("dispatch wheel event");
        cx.run_until_parked();

        // Should NOT have jumped instantly to full 80px target on frame 0.
        let after_event = f32::from(list_state.scroll_px_offset_for_scrollbar().y);
        assert!(
            after_event > -60.0,
            "balanced policy must not snap instantly, got {after_event}"
        );

        cx.executor().advance_clock(Duration::from_millis(24));
        let ran = win
            .update(cx, |_, window, cx| window.simulate_next_frame(cx))
            .expect("simulate_next_frame");
        assert!(ran > 0, "expected smooth scroll RAF wakeup on plugins list");
        cx.run_until_parked();

        let mid = f32::from(list_state.scroll_px_offset_for_scrollbar().y);
        assert!(
            mid < -2.0 && mid > -80.0,
            "expected mid-flight glide on plugins list, got {mid}"
        );

        for _ in 0..45 {
            cx.executor().advance_clock(Duration::from_millis(16));
            let _ = win.update(cx, |_, window, cx| window.simulate_next_frame(cx));
            cx.run_until_parked();
        }
        let settled = f32::from(list_state.scroll_px_offset_for_scrollbar().y);
        assert!(
            (settled + 80.0).abs() < 2.0,
            "expected plugins list to settle near -80px, got {settled}"
        );
        let idle_raf = win
            .update(cx, |_, window, cx| window.simulate_next_frame(cx))
            .expect("simulate_next_frame");
        assert_eq!(idle_raf, 0, "plugins list must not spin RAF after settling");

        // 2. Low-End policy: discrete wheel snaps immediately with 0 RAFs.
        let low_ui = CorePluginsUiState::default();
        let low_state = low_ui.list_state.clone();
        let low_win = cx.open_window(size(px(560.0), px(480.0)), move |_, _| {
            PluginsScrollHarness {
                ui: low_ui,
                descriptors,
                theme,
                motion: MotionPolicy::low_end(),
            }
        });
        cx.run_until_parked();

        let low_vp = low_state.viewport_bounds();
        let low_pos = point(
            low_vp.origin.x + low_vp.size.width * 0.5,
            low_vp.origin.y + low_vp.size.height * 0.5,
        );
        cx.update_window(low_win.into(), |_, window, cx| {
            window.dispatch_event(
                ScrollEvent {
                    position: low_pos,
                    delta: ScrollDelta::Lines(point(0.0, -4.0)),
                    ..Default::default()
                }
                .to_platform_input(),
                cx,
            );
        })
        .expect("dispatch wheel event");
        cx.run_until_parked();

        let low_y = f32::from(low_state.scroll_px_offset_for_scrollbar().y);
        assert!(
            (low_y + 80.0).abs() < 2.0,
            "low-end policy must snap immediately to -80px, got {low_y}"
        );
        let low_raf = low_win
            .update(cx, |_, window, cx| window.simulate_next_frame(cx))
            .expect("simulate_next_frame");
        assert_eq!(low_raf, 0, "low-end policy must schedule 0 RAFs");
    }
}
