//! Interactive Core **Preferences -> Keybindings** tab (`P0.2`).
//!
//! Features:
//! - Unified catalog of Core built-in actions and all active plugin commands
//! - Live search filter (by command title, command ID, category, or chord)
//! - Filter chips (`All` / `Customized` / `Conflicts`)
//! - Live chord recording (click **Record**, press any key combination, `Esc` cancels)
//! - Explicit **Unbind**, per-action **Reset**, and global **Reset All**
//! - Real-time conflict warning banner & per-row conflict badges backed by
//!   `CommandRegistry::detect_keybinding_conflicts`
//! - Immediate persistence to `config.toml` and live `sync_keybindings()`

use crate::i18n::AppSettingsKey;
use crate::workbench::actions::{CoreActionDefault, core_default_keybindings};
use gpui_kit::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, Keystroke, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, div, px,
};
use pawsh_components::{
    Badge, Banner, Button, ButtonVariant, Card, ControlSize, EmptyState, IconButton, SearchInput,
    SectionHeader, SegmentedControl, SegmentedItem, SegmentedPillStyle, TextEditState, Tone,
    VirtualList, VirtualScrollHandle,
};
use pawsh_config::{KeybindingConflict, KeybindingOverride, KeybindingPlatform, KeybindingsConfig};
use pawsh_core::I18nSnapshot;
use pawsh_motion::{MotionPolicy, SmoothScrollExt};
use pawsh_plugin_api::{CommandRegistry, CommandSpec};
use pawsh_ui::icons::IconName;
use pawsh_ui::ui_rem;
use pawsh_ui::{I18nUiExt, LocalizedTextExt, ResolvedTheme};
use rustc_hash::FxHasher;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::rc::Rc;

/// Canonical slug for Core's built-in `Keybindings` preferences tab.
pub const TAB_KEYBINDINGS: &str = "keybindings";

/// Filter mode for the Preferences -> Keybindings table.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum KeybindingsFilterMode {
    #[default]
    All,
    Customized,
    Conflicts,
}

impl KeybindingsFilterMode {
    pub const fn to_index(self) -> usize {
        match self {
            Self::All => 0,
            Self::Customized => 1,
            Self::Conflicts => 2,
        }
    }

    pub const fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::Customized,
            2 => Self::Conflicts,
            _ => Self::All,
        }
    }
}

/// Cached filtered keybinding rows to avoid rebuilding & lowercasing 150+ rows on every scroll frame.
#[doc(hidden)]
#[derive(Clone, Debug)]
pub struct KeybindingsFilterCache {
    fingerprint: u64,
    total_rows: usize,
    total_customized: usize,
    filtered: Rc<[EditableKeybindingRow]>,
    action_titles: Rc<HashMap<String, SharedString>>,
}

/// Interactive UI state for Preferences -> Keybindings owned by `CoreState`.
#[derive(Clone, Debug, Default)]
pub struct CoreKeybindingsUiState {
    pub search_input: TextEditState,
    pub search_focused: bool,
    pub filter_mode: KeybindingsFilterMode,
    /// Action/command ID currently capturing a live keystroke chord (`None` when idle).
    pub recording_action_id: Option<String>,
    #[doc(hidden)]
    pub scroll_handle: VirtualScrollHandle,
    #[doc(hidden)]
    pub filter_cache: Rc<RefCell<Option<KeybindingsFilterCache>>>,
}

/// Actions emitted by Core's `Keybindings` preferences tab.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CoreKeybindingsAction {
    FocusSearch,
    SetSearchSelection {
        anchor: Option<usize>,
        cursor: usize,
    },
    ClearSearch,
    SetFilterMode(KeybindingsFilterMode),
    StartRecording(String),
    CancelRecording,
    CommitChord {
        action_id: String,
        chord: String,
    },
    UnbindAction(String),
    ResetAction(String),
    ResetAll,
}

pub type CoreKeybindingsCallback =
    Rc<dyn Fn(CoreKeybindingsAction, &mut gpui_kit::Window, &mut gpui_kit::App)>;

/// Converts a GPUI [`Keystroke`] into canonical GPUI chord syntax (e.g. `"ctrl-shift-k"`,
/// `"cmd-alt-p"`, `"f3"`). Returns `None` for bare modifier keys or empty keys.
pub fn format_gpui_keystroke_as_chord(ks: &Keystroke) -> Option<String> {
    let key = ks.key.trim().to_ascii_lowercase();
    if key.is_empty()
        || matches!(
            key.as_str(),
            "control"
                | "ctrl"
                | "alt"
                | "option"
                | "shift"
                | "platform"
                | "cmd"
                | "super"
                | "meta"
                | "function"
                | "capslock"
        )
    {
        return None;
    }

    let mut parts: Vec<&str> = Vec::with_capacity(5);
    if ks.modifiers.control {
        parts.push("ctrl");
    }
    if ks.modifiers.alt {
        parts.push("alt");
    }
    if ks.modifiers.shift {
        parts.push("shift");
    }
    if ks.modifiers.platform {
        parts.push("cmd");
    }

    let normalized_key = match key.as_str() {
        " " => "space",
        other => other,
    };
    parts.push(normalized_key);
    Some(parts.join("-"))
}

/// Formats a GPUI chord string into clean, readable platform keycaps (e.g. `"ctrl-alt-b"` -> `["Ctrl", "Alt", "B"]`).
pub fn format_chord_display(chord: &str, is_macos: bool) -> String {
    let trimmed = chord.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let (prefix_str, trailing_minus) = if trimmed == "-" {
        ("", true)
    } else if let Some(p) = trimmed.strip_suffix("--") {
        (p, true)
    } else {
        (trimmed, false)
    };

    let mut tokens: Vec<String> = prefix_str
        .split('-')
        .filter(|p| !p.is_empty())
        .map(|part| match part.to_ascii_lowercase().as_str() {
            "cmd" | "super" | "platform" => if is_macos { "⌘" } else { "Super" }.to_string(),
            "ctrl" | "control" => if is_macos { "⌃" } else { "Ctrl" }.to_string(),
            "alt" | "option" => if is_macos { "⌥" } else { "Alt" }.to_string(),
            "shift" => if is_macos { "⇧" } else { "Shift" }.to_string(),
            "enter" | "return" => "Enter".to_string(),
            "escape" | "esc" => "Esc".to_string(),
            "tab" => "Tab".to_string(),
            "space" => "Space".to_string(),
            "backspace" => "Backspace".to_string(),
            "delete" => "Del".to_string(),
            "pageup" => "PgUp".to_string(),
            "pagedown" => "PgDn".to_string(),
            "up" => "↑".to_string(),
            "down" => "↓".to_string(),
            "left" => "←".to_string(),
            "right" => "→".to_string(),
            other if other.len() == 1 => other.to_ascii_uppercase(),
            other if other.starts_with('f') && other[1..].chars().all(|c| c.is_ascii_digit()) => {
                other.to_ascii_uppercase()
            }
            other => other.to_string(),
        })
        .collect();

    if trailing_minus {
        tokens.push("-".to_string());
    }
    if is_macos {
        tokens.join("")
    } else {
        tokens.join("+")
    }
}

/// View row describing one editable command/action in Preferences -> Keybindings.
#[derive(Clone, Debug)]
pub(crate) struct EditableKeybindingRow {
    pub(crate) action_id: String,
    pub(crate) title: SharedString,
    pub(crate) category: String,
    pub(crate) effective_chords: Vec<String>,
    pub(crate) is_customized: bool,
    pub(crate) is_unbound: bool,
    pub(crate) has_conflict: bool,
}

pub(crate) fn build_editable_rows(
    commands: &CommandRegistry,
    overrides: &KeybindingsConfig,
    conflicts: &[KeybindingConflict],
    i18n: &I18nSnapshot,
) -> Vec<EditableKeybindingRow> {
    let platform = KeybindingPlatform::current();
    let split_close_active = commands
        .get(&pawsh_plugin_api::CommandId::from("split.close_pane"))
        .is_some();
    let core_defaults: Vec<CoreActionDefault> = core_default_keybindings(split_close_active);
    let mut core_map: HashMap<&str, Vec<String>> = HashMap::new();
    for entry in &core_defaults {
        let chords: Vec<String> = entry
            .chords_for_platform(platform)
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        core_map.insert(entry.action_id, chords);
    }

    let mut conflict_ids: HashSet<&str> = HashSet::new();
    for c in conflicts {
        conflict_ids.insert(c.first_action_id.as_str());
        conflict_ids.insert(c.second_action_id.as_str());
    }

    let mut seen: HashSet<String> = HashSet::new();
    let mut rows = Vec::new();

    for spec in commands.all() {
        let id_str = spec.id.as_str();
        // Skip dynamic profile 10+ entries and synthetic SelectTab1-9 placeholder
        if id_str == "core.select_tab_1_9" {
            continue;
        }
        if let Some(rest) = id_str.strip_prefix("core.profile.")
            && rest.parse::<usize>().is_ok_and(|idx| idx >= 9)
        {
            continue;
        }
        seen.insert(id_str.to_string());

        let default_chords = core_map.get(id_str).cloned().unwrap_or_else(|| {
            spec.default_chords_for_platform(platform)
                .into_iter()
                .map(ToString::to_string)
                .collect()
        });

        let (effective_chords, is_customized, is_unbound) =
            resolve_override_state(overrides.get(id_str), &default_chords);

        rows.push(EditableKeybindingRow {
            action_id: id_str.to_string(),
            title: localized_spec_title(spec, i18n),
            category: spec.category.clone(),
            effective_chords,
            is_customized,
            is_unbound,
            has_conflict: conflict_ids.contains(id_str),
        });
    }

    // Also include any remaining Core defaults not directly registered in CommandRegistry (e.g. select_tab_1..9)
    for entry in &core_defaults {
        if seen.contains(entry.action_id) {
            continue;
        }
        let default_chords: Vec<String> = entry
            .chords_for_platform(platform)
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        let (effective_chords, is_customized, is_unbound) =
            resolve_override_state(overrides.get(entry.action_id), &default_chords);
        rows.push(EditableKeybindingRow {
            action_id: entry.action_id.to_string(),
            title: SharedString::new_static(entry.fallback_title),
            category: entry.category.to_string(),
            effective_chords,
            is_customized,
            is_unbound,
            has_conflict: conflict_ids.contains(entry.action_id),
        });
    }

    rows
}

fn resolve_override_state(
    ov: Option<&KeybindingOverride>,
    default_chords: &[String],
) -> (Vec<String>, bool, bool) {
    match ov {
        Some(KeybindingOverride::Unbound) => (Vec::new(), true, true),
        Some(other) => {
            let eff: Vec<String> = other
                .chords()
                .into_iter()
                .map(ToString::to_string)
                .collect();
            let customized = eff != default_chords;
            (eff, customized, false)
        }
        None => (default_chords.to_vec(), false, false),
    }
}

fn localized_spec_title(spec: &CommandSpec, i18n: &I18nSnapshot) -> SharedString {
    i18n.get_parts(&["cmd.", spec.id.as_str(), ".title"])
        .map_or_else(
            || SharedString::from(spec.title.clone()),
            LocalizedTextExt::into_shared,
        )
}

fn compute_keybindings_cache_fingerprint(
    ui_state: &CoreKeybindingsUiState,
    commands: &CommandRegistry,
    overrides: &KeybindingsConfig,
    conflicts: &[KeybindingConflict],
    i18n: &I18nSnapshot,
) -> u64 {
    let mut h = FxHasher::default();
    ui_state.search_input.text().hash(&mut h);
    ui_state.filter_mode.to_index().hash(&mut h);
    i18n.revision().hash(&mut h);
    commands.all().len().hash(&mut h);
    for spec in commands.all() {
        spec.id.as_str().hash(&mut h);
        spec.title.hash(&mut h);
    }
    overrides.bindings.len().hash(&mut h);
    for (k, v) in &overrides.bindings {
        k.hash(&mut h);
        std::mem::discriminant(v).hash(&mut h);
        for ch in v.chords() {
            ch.hash(&mut h);
        }
    }
    conflicts.len().hash(&mut h);
    for c in conflicts {
        c.normalized_chord.hash(&mut h);
        c.first_action_id.hash(&mut h);
        c.second_action_id.hash(&mut h);
    }
    h.finish()
}

fn resolve_cached_keybindings(
    ui_state: &CoreKeybindingsUiState,
    commands: &CommandRegistry,
    overrides: &KeybindingsConfig,
    conflicts: &[KeybindingConflict],
    i18n: &I18nSnapshot,
    is_macos: bool,
) -> KeybindingsFilterCache {
    let fp = compute_keybindings_cache_fingerprint(ui_state, commands, overrides, conflicts, i18n);
    if let Some(ref cached) = *ui_state.filter_cache.borrow()
        && cached.fingerprint == fp
    {
        return cached.clone();
    }

    let all_rows = build_editable_rows(commands, overrides, conflicts, i18n);
    let total_rows = all_rows.len();
    let total_customized = all_rows.iter().filter(|r| r.is_customized).count();
    let action_titles: HashMap<String, SharedString> = all_rows
        .iter()
        .map(|r| (r.action_id.clone(), r.title.clone()))
        .collect();

    let query_tokens: Vec<String> = ui_state
        .search_input
        .text()
        .split_whitespace()
        .map(str::to_lowercase)
        .filter(|s| !s.is_empty())
        .collect();

    let filtered: Vec<EditableKeybindingRow> = all_rows
        .into_iter()
        .filter(|row| match ui_state.filter_mode {
            KeybindingsFilterMode::All => true,
            KeybindingsFilterMode::Customized => row.is_customized,
            KeybindingsFilterMode::Conflicts => row.has_conflict,
        })
        .filter(|row| {
            if query_tokens.is_empty() {
                return true;
            }
            let title_l = row.title.to_lowercase();
            let id_l = row.action_id.to_lowercase();
            let cat_l = row.category.to_lowercase();
            let chords_l = row
                .effective_chords
                .iter()
                .map(|c| {
                    format!(
                        "{} {}",
                        c.to_lowercase(),
                        format_chord_display(c, is_macos).to_lowercase()
                    )
                })
                .collect::<Vec<_>>()
                .join(" ");
            query_tokens.iter().all(|tok| {
                title_l.contains(tok)
                    || id_l.contains(tok)
                    || cat_l.contains(tok)
                    || chords_l.contains(tok)
            })
        })
        .collect();

    let next = KeybindingsFilterCache {
        fingerprint: fp,
        total_rows,
        total_customized,
        filtered: Rc::from(filtered),
        action_titles: Rc::new(action_titles),
    };
    *ui_state.filter_cache.borrow_mut() = Some(next.clone());
    next
}

/// Renders Core's interactive **Preferences -> Keybindings** tab with cached filtering and
/// `uniform_list` virtualization for silky scroll performance across 150–300+ commands.
#[allow(
    clippy::too_many_arguments,
    reason = "GPUI keybindings tab threads independent state slices, theme, and callback"
)]
pub fn render_keybindings_tab(
    ui_state: &CoreKeybindingsUiState,
    commands: &CommandRegistry,
    overrides: &KeybindingsConfig,
    conflicts: &[KeybindingConflict],
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreKeybindingsCallback,
) -> AnyElement {
    let ct = &theme.components;
    let is_macos = cfg!(target_os = "macos");

    let cached =
        resolve_cached_keybindings(ui_state, commands, overrides, conflicts, i18n, is_macos);
    let total_rows = cached.total_rows;
    let total_customized = cached.total_customized;
    let total_conflicts = conflicts.len();
    let filtered = cached.filtered;

    let mut pinned = div()
        .w_full()
        .flex_shrink_0()
        .flex()
        .flex_col()
        .gap(ui_rem(10.0))
        .child(
            SectionHeader::new(i18n.msg_shared(AppSettingsKey::KeybindingsSection), ct)
                .icon(IconName::Command)
                .trailing_element(
                    Button::new(
                        "core-kb-reset-all",
                        i18n.msg_shared(AppSettingsKey::KeybindingsResetAll),
                        ct,
                    )
                    .variant(ButtonVariant::Secondary)
                    .size(ControlSize::Xs)
                    .icon(IconName::RotateCcw)
                    .disabled(overrides.is_empty())
                    .motion(*motion)
                    .on_click({
                        let cb = Rc::clone(on_action);
                        move |window, cx| cb(CoreKeybindingsAction::ResetAll, window, cx)
                    }),
                ),
        );

    // Conflict warning banner if any conflicts exist
    if total_conflicts > 0 {
        let preview_chords: Vec<String> = conflicts
            .iter()
            .take(3)
            .map(|c| {
                format!(
                    "{} ({} / {})",
                    format_chord_display(&c.normalized_chord, is_macos),
                    c.first_action_id,
                    c.second_action_id,
                )
            })
            .collect();
        let detail = preview_chords.join(" · ");
        pinned = pinned.child(
            Banner::new("core-kb-conflict-banner", detail, ct)
                .title(
                    i18n.fmt_shared(AppSettingsKey::keybindings_conflict_banner(total_conflicts)),
                )
                .tone(Tone::Warning)
                .icon(IconName::AlertTriangle)
                .motion(*motion),
        );
    }

    // Search bar & filter mode chips
    let search_focus_cb = Rc::clone(on_action);
    let search_sel_cb = Rc::clone(on_action);
    let search_clear_cb = Rc::clone(on_action);
    let search = SearchInput::new(
        "core-kb-search",
        ui_state.search_input.text().to_string(),
        IconName::Search,
        ct,
    )
    .state(&ui_state.search_input)
    .placeholder(i18n.msg_shared(AppSettingsKey::KeybindingsSearchPlaceholder))
    .focused(ui_state.search_focused)
    .size(ControlSize::Md)
    .clear_icon(IconName::Close)
    .clear_tooltip(i18n.msg_shared(AppSettingsKey::KeybindingsClearSearch))
    .result_count(filtered.len().to_string())
    .motion(*motion)
    .on_focus(move |window, cx| search_focus_cb(CoreKeybindingsAction::FocusSearch, window, cx))
    .on_selection_change(move |anchor, cursor, window, cx| {
        search_sel_cb(
            CoreKeybindingsAction::SetSearchSelection { anchor, cursor },
            window,
            cx,
        );
    })
    .on_clear(move |window, cx| search_clear_cb(CoreKeybindingsAction::ClearSearch, window, cx));

    let filter_cb = Rc::clone(on_action);
    let filter_seg = SegmentedControl::new(
        "core-kb-filter-seg",
        vec![
            SegmentedItem::new(format!(
                "{} ({})",
                i18n.msg(AppSettingsKey::KeybindingsFilterAll),
                total_rows
            )),
            SegmentedItem::new(format!(
                "{} ({})",
                i18n.msg(AppSettingsKey::KeybindingsFilterCustomized),
                total_customized
            )),
            SegmentedItem::new(format!(
                "{} ({})",
                i18n.msg(AppSettingsKey::KeybindingsFilterConflicts),
                total_conflicts
            )),
        ],
        ui_state.filter_mode.to_index(),
        ct,
    )
    .size(ControlSize::Xs)
    .compact()
    .pill_style(SegmentedPillStyle::Elevated)
    .motion(*motion)
    .on_change(move |idx, window, cx| {
        filter_cb(
            CoreKeybindingsAction::SetFilterMode(KeybindingsFilterMode::from_index(idx)),
            window,
            cx,
        );
    });

    pinned = pinned.child(search).child(
        div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .child(filter_seg),
    );

    // Recording prompt banner when actively capturing a chord
    if let Some(ref rec_id) = ui_state.recording_action_id {
        let rec_label = cached
            .action_titles
            .get(rec_id)
            .map_or_else(|| rec_id.clone(), ToString::to_string);
        let cancel_cb = Rc::clone(on_action);
        pinned = pinned.child(
            Banner::new(
                "core-kb-recording-banner",
                i18n.fmt_shared(AppSettingsKey::keybindings_recording_hint(&rec_label)),
                ct,
            )
            .title(i18n.msg_shared(AppSettingsKey::KeybindingsRecordingTitle))
            .tone(Tone::Accent)
            .icon(IconName::Keyboard)
            .action(
                i18n.msg_shared(AppSettingsKey::KeybindingsCancelRecord),
                move |window, cx| cancel_cb(CoreKeybindingsAction::CancelRecording, window, cx),
            )
            .motion(*motion),
        );
    }

    let mut root = div()
        .size_full()
        .min_h(px(0.0))
        .min_w(ui_rem(0.0))
        .flex()
        .flex_col()
        .gap(ui_rem(10.0))
        .child(pinned);

    // Virtualized list of editable keybinding rows
    if filtered.is_empty() {
        root = root.child(
            div()
                .id("core-kb-empty-scroll")
                .flex_1()
                .min_h(px(0.0))
                .w_full()
                .overflow_y_scroll()
                .child(
                    Card::new(ct).padding(8.0).motion(*motion).child(
                        EmptyState::new(i18n.msg_shared(AppSettingsKey::KeybindingsEmpty), ct)
                            .icon(IconName::Search)
                            .motion(*motion),
                    ),
                )
                .smooth_scroll()
                .motion(*motion),
        );
    } else {
        let row_h = if ct.metrics.row_pad_y <= 5.0 {
            49.0
        } else {
            55.0
        };
        let rows_rc = Rc::clone(&filtered);
        let rec_id_opt = ui_state.recording_action_id.clone();
        let i18n_owned = i18n.clone();
        let theme_rc = Rc::new(theme.clone());
        let motion_copy = *motion;
        let on_action_rc = Rc::clone(on_action);

        let vlist = VirtualList::uniform(
            "core-kb-vlist",
            rows_rc.len(),
            ui_rem(row_h),
            move |range, _w, _cx| {
                let mut out = Vec::with_capacity(range.len());
                for idx in range {
                    if let Some(row) = rows_rc.get(idx) {
                        let is_recording =
                            rec_id_opt.as_deref().is_some_and(|id| id == row.action_id);
                        out.push(div().w_full().h(ui_rem(row_h)).pb(ui_rem(5.0)).child(
                            render_keybinding_row(
                                row,
                                is_recording,
                                is_macos,
                                &i18n_owned,
                                &theme_rc,
                                &motion_copy,
                                &on_action_rc,
                            ),
                        ));
                    }
                }
                out
            },
        )
        .motion(*motion)
        .track_scroll(&ui_state.scroll_handle)
        .flex_1()
        .min_h(px(0.0))
        .w_full();

        root = root.child(vlist);
    }

    root.into_any_element()
}

#[allow(
    clippy::too_many_arguments,
    reason = "GPUI row renderer receives independent display state, theme, and callback"
)]
fn render_keybinding_row(
    row: &EditableKeybindingRow,
    is_recording: bool,
    is_macos: bool,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreKeybindingsCallback,
) -> AnyElement {
    let ct = &theme.components;

    let mut title_line = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(ui_rem(5.0))
        .min_w(ui_rem(0.0))
        .child(
            div()
                .min_w(ui_rem(0.0))
                .text_size(ui_rem(12.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(ct.text)
                .whitespace_nowrap()
                .truncate()
                .child(row.title.clone()),
        );

    if row.has_conflict {
        title_line = title_line.child(
            div().flex_shrink_0().child(
                Badge::new(
                    i18n.msg_shared(AppSettingsKey::KeybindingsBadgeConflict),
                    ct,
                )
                .tone(Tone::Warning)
                .size(ControlSize::Xs),
            ),
        );
    }
    if row.is_unbound {
        title_line = title_line.child(
            div().flex_shrink_0().child(
                Badge::new(i18n.msg_shared(AppSettingsKey::KeybindingsBadgeUnbound), ct)
                    .tone(Tone::Neutral)
                    .size(ControlSize::Xs),
            ),
        );
    } else if row.is_customized {
        title_line = title_line.child(
            div().flex_shrink_0().child(
                Badge::new(i18n.msg_shared(AppSettingsKey::KeybindingsBadgeCustom), ct)
                    .tone(Tone::Accent)
                    .size(ControlSize::Xs),
            ),
        );
    }

    let cat_lower = row.category.to_ascii_lowercase();
    let cat_key = format!("cmd.category.{cat_lower}");
    let cat_resolved = i18n.t(&cat_key);
    let cat_label = if cat_resolved.as_ref() == cat_key {
        row.category.clone()
    } else {
        cat_resolved.into_owned()
    };

    let left = div()
        .flex_1()
        .min_w(ui_rem(140.0))
        .flex()
        .flex_col()
        .gap(ui_rem(1.5))
        .child(title_line)
        .child(
            div()
                .min_w(ui_rem(0.0))
                .text_size(ui_rem(10.0))
                .text_color(ct.text_muted)
                .whitespace_nowrap()
                .truncate()
                .child(cat_label),
        );

    let mut chords_box = div()
        .flex()
        .flex_row()
        .items_center()
        .flex_wrap()
        .gap(ui_rem(4.0))
        .flex_shrink_0();

    if is_recording {
        chords_box = chords_box.child(
            Badge::new(i18n.msg_shared(AppSettingsKey::KeybindingsPressKeys), ct)
                .tone(Tone::Accent)
                .bordered(true)
                .size(ControlSize::Sm),
        );
    } else if row.effective_chords.is_empty() {
        chords_box = chords_box.child(
            div()
                .px(ui_rem(6.0))
                .py(ui_rem(2.0))
                .rounded(ui_rem(ct.radius_xs))
                .text_size(ui_rem(10.5))
                .text_color(ct.text_muted)
                .child(i18n.msg_shared(AppSettingsKey::KeybindingsUnboundLabel)),
        );
    } else {
        for chord in &row.effective_chords {
            chords_box = chords_box.child(
                Badge::new(format_chord_display(chord, is_macos), ct)
                    .tone(if row.has_conflict {
                        Tone::Warning
                    } else {
                        Tone::Neutral
                    })
                    .bordered(true)
                    .monospace(true)
                    .size(ControlSize::Sm),
            );
        }
    }

    let action_id_rec = row.action_id.clone();
    let action_id_unbind = row.action_id.clone();
    let action_id_reset = row.action_id.clone();

    let rec_cb = Rc::clone(on_action);
    let record_btn = Button::new(
        SharedString::from(format!("kb-rec-{}", row.action_id)),
        if is_recording {
            i18n.msg_shared(AppSettingsKey::KeybindingsCancelRecord)
        } else {
            i18n.msg_shared(AppSettingsKey::KeybindingsRecord)
        },
        ct,
    )
    .variant(if is_recording {
        ButtonVariant::Primary
    } else {
        ButtonVariant::Secondary
    })
    .size(ControlSize::Xs)
    .motion(*motion)
    .on_click(move |window, cx| {
        if is_recording {
            rec_cb(CoreKeybindingsAction::CancelRecording, window, cx);
        } else {
            rec_cb(
                CoreKeybindingsAction::StartRecording(action_id_rec.clone()),
                window,
                cx,
            );
        }
    });

    let mut controls = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .justify_end()
        .items_center()
        .gap(ui_rem(4.0))
        .child(chords_box)
        .child(record_btn);

    if !row.effective_chords.is_empty() {
        let unbind_cb = Rc::clone(on_action);
        controls = controls.child(
            IconButton::new(
                SharedString::from(format!("kb-unbind-{}", row.action_id)),
                IconName::Close,
                ct,
            )
            .variant(ButtonVariant::Ghost)
            .danger_hover(true)
            .size(ControlSize::Xs)
            .tooltip(i18n.msg_shared(AppSettingsKey::KeybindingsUnbind))
            .motion(*motion)
            .on_click(move |window, cx| {
                unbind_cb(
                    CoreKeybindingsAction::UnbindAction(action_id_unbind.clone()),
                    window,
                    cx,
                );
            }),
        );
    }

    if row.is_customized {
        let reset_cb = Rc::clone(on_action);
        controls = controls.child(
            IconButton::new(
                SharedString::from(format!("kb-reset-{}", row.action_id)),
                IconName::RotateCcw,
                ct,
            )
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Xs)
            .tooltip(i18n.msg_shared(AppSettingsKey::KeybindingsReset))
            .motion(*motion)
            .on_click(move |window, cx| {
                reset_cb(
                    CoreKeybindingsAction::ResetAction(action_id_reset.clone()),
                    window,
                    cx,
                );
            }),
        );
    }

    div()
        .w_full()
        .h_full()
        .min_w(ui_rem(0.0))
        .overflow_hidden()
        .px(ui_rem(ct.metrics.row_pad_x))
        .py(ui_rem(ct.metrics.row_pad_y))
        .rounded(ui_rem(ct.radius_md))
        .bg(if is_recording {
            ct.accent_subtle
        } else {
            ct.control_bg
        })
        .border_1()
        .border_color(if is_recording {
            ct.accent
        } else if row.has_conflict {
            ct.warning.alpha(0.60)
        } else {
            ct.border_subtle
        })
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(ui_rem(8.0))
        .child(left)
        .child(controls)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::Modifiers;

    #[test]
    fn keystroke_formats_as_canonical_gpui_chord_and_ignores_bare_modifiers() {
        let ks = Keystroke {
            modifiers: Modifiers {
                control: true,
                alt: true,
                shift: false,
                platform: false,
                function: false,
            },
            key: "b".to_string(),
            key_char: None,
        };
        assert_eq!(
            format_gpui_keystroke_as_chord(&ks).as_deref(),
            Some("ctrl-alt-b")
        );

        let bare_mod = Keystroke {
            modifiers: Modifiers::control(),
            key: "control".to_string(),
            key_char: None,
        };
        assert_eq!(format_gpui_keystroke_as_chord(&bare_mod), None);

        assert_eq!(format_chord_display("ctrl-alt-b", false), "Ctrl+Alt+B");
        assert_eq!(format_chord_display("cmd-shift-t", true), "⌘⇧T");
        assert_eq!(format_chord_display("ctrl--", false), "Ctrl+-");
    }

    #[gpui_kit::test]
    fn keybindings_virtualized_list_renders_large_catalog_and_reuses_filter_cache(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use crate::i18n::test_snapshot_for_locale;
        use gpui_kit::{AppContext, Context, Render, Window, size};
        use pawsh_core::{Locale, SurfaceStyle, ThemePalette};

        struct KbHarness {
            ui: CoreKeybindingsUiState,
            commands: CommandRegistry,
            overrides: KeybindingsConfig,
            theme: ResolvedTheme,
        }

        impl Render for KbHarness {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
                let i18n = test_snapshot_for_locale(Locale::En);
                let on_action: CoreKeybindingsCallback = Rc::new(|_, _, _| {});
                div()
                    .w(px(620.0))
                    .h(px(600.0))
                    .p(px(12.0))
                    .child(render_keybindings_tab(
                        &self.ui,
                        &self.commands,
                        &self.overrides,
                        &[],
                        &i18n,
                        &self.theme,
                        &MotionPolicy::instant(),
                        &on_action,
                    ))
            }
        }

        let mut commands = CommandRegistry::new();
        for i in 0..160 {
            commands.register(
                CommandSpec::new(
                    format!("cmd.bulk.action_{i}"),
                    "pawsh.core",
                    format!("Bulk Action {i}"),
                )
                .with_category("Terminal"),
            );
        }
        let ui = CoreKeybindingsUiState::default();
        let overrides = KeybindingsConfig::default();
        let i18n = test_snapshot_for_locale(Locale::En);
        let first = resolve_cached_keybindings(&ui, &commands, &overrides, &[], &i18n, false);
        let second = resolve_cached_keybindings(&ui, &commands, &overrides, &[], &i18n, false);
        assert!(Rc::ptr_eq(&first.filtered, &second.filtered));
        assert!(
            first.filtered.len() >= 160,
            "expected >= 160 editable keybindings (built-ins + 160 custom), got {}",
            first.filtered.len()
        );
        assert_eq!(first.total_rows, first.filtered.len());

        let theme =
            ResolvedTheme::resolve(&ThemePalette::core_default(), &SurfaceStyle::core_opaque());
        let win = cx.open_window(size(px(640.0), px(640.0)), move |_, _| KbHarness {
            ui,
            commands,
            overrides,
            theme,
        });
        cx.run_until_parked();
        cx.update_window(win.into(), |_, window, cx| {
            window.draw(cx).clear(cx);
        })
        .unwrap();
    }
}
