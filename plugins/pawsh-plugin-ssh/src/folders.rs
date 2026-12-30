//! Hierarchical slash-separated SSH host folders (`"Prod/EU/DB"`), backward-compatible flat
//! `group` normalization/migration, expandable/collapsible folder tree builder, drag-and-drop
//! host reparenting, and keyboard-accessible "Move to folder…" modal (`OVERLAY_MOVE_TO_FOLDER`).

use crate::i18n::SshKey;
use crate::state::{SshInputFocus, SshUiMessage, SshUiState};
use crate::ui_plugin::ACTIONS;
use gpui_kit::{
    AnyElement, Context, FontWeight, Hsla, InteractiveElement, IntoElement, ListSizingBehavior,
    MouseButton, ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, Window,
    div,
};
use pawsh_core::CoreKey;
use pawsh_plugin_api::HostAction;
use pawsh_ssh::{ProfileId, SshProfile};
use pawsh_ui::components::{
    Badge, Button, ButtonVariant, ControlSize, Divider, Icon, ListRow, Modal, TextInput, Tone,
    VirtualList,
};
use pawsh_ui::motion::{MotionPolicy, lerp_hsla, with_hover_motion};
use pawsh_ui::ui_rem;
use pawsh_ui::{HostActionSink, IconName, ResolvedTheme, WorkspaceRenderView, render_icon};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::rc::Rc;
use std::sync::Arc;

/// Maximum nesting depth permitted for SSH host folder paths.
pub const MAX_FOLDER_DEPTH: usize = 12;

/// Maximum UTF-8 character count permitted for each individual folder path segment.
pub const MAX_FOLDER_SEGMENT_LEN: usize = 64;

/// Normalizes a raw host folder/group path into a canonical slash-separated hierarchy.
///
/// Examples:
/// - `"Prod"` -> `Some("Prod")` (100% backward-compatible with legacy single-level `group`)
/// - `"Prod/EU/DB"` -> `Some("Prod/EU/DB")`
/// - `"\\Prod\\\\EU/"` -> `Some("Prod/EU")`
/// - `" /  Prod /  EU / "` -> `Some("Prod/EU")`
/// - `""`, `"   "`, `"///"` -> `None`
pub fn normalize_folder_path(raw: &str) -> Option<String> {
    let mut segments: Vec<String> = Vec::new();
    for part in raw.replace('\\', "/").split('/') {
        let cleaned: String = part
            .chars()
            .filter(|c| !c.is_control())
            .collect::<String>()
            .trim()
            .chars()
            .take(MAX_FOLDER_SEGMENT_LEN)
            .collect();
        let trimmed = cleaned.trim();
        if !trimmed.is_empty() {
            segments.push(trimmed.to_string());
            if segments.len() >= MAX_FOLDER_DEPTH {
                break;
            }
        }
    }
    if segments.is_empty() {
        None
    } else {
        Some(segments.join("/"))
    }
}

/// Normalizes an optional folder/group path string via [`normalize_folder_path`].
#[inline]
pub fn normalize_optional_folder_path(raw: Option<&str>) -> Option<String> {
    raw.and_then(normalize_folder_path)
}

/// Migrates/normalizes a single [`SshProfile::group`] field in place.
/// Returns `true` if `profile.group` changed.
pub fn migrate_profile_group(profile: &mut SshProfile) -> bool {
    let normalized = normalize_optional_folder_path(profile.group.as_deref());
    if profile.group == normalized {
        false
    } else {
        profile.group = normalized;
        true
    }
}

/// Returns every ancestor folder path from root down to `path` inclusive.
///
/// Example: `"Prod/EU/DB"` -> `["Prod", "Prod/EU", "Prod/EU/DB"]`.
pub fn folder_ancestors(path: &str) -> Vec<String> {
    let Some(norm) = normalize_folder_path(path) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut current = String::new();
    for seg in norm.split('/') {
        if !current.is_empty() {
            current.push('/');
        }
        current.push_str(seg);
        out.push(current.clone());
    }
    out
}

/// Returns the leaf folder display name for a normalized folder path (e.g. `"Prod/EU/DB"` -> `"DB"`).
pub fn folder_leaf_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// Collects every distinct normalized folder path (including intermediate parent prefixes)
/// across `profiles`, sorted deterministically case-insensitively.
pub fn collect_all_folder_paths(profiles: &[Arc<SshProfile>]) -> Vec<String> {
    let mut unique = BTreeSet::new();
    for profile in profiles {
        if let Some(ref raw) = profile.group {
            for ancestor in folder_ancestors(raw) {
                unique.insert(ancestor);
            }
        }
    }
    let mut list: Vec<String> = unique.into_iter().collect();
    list.sort_by(|a, b| cmp_ascii_case_insensitive(a, b));
    list
}

/// One node inside the hierarchical SSH saved-hosts folder tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderTreeNode {
    /// Canonical full slash-separated folder path (e.g. `"Prod/EU/DB"`).
    pub full_path: String,
    /// Display name of this folder segment (e.g. `"DB"`).
    pub name: String,
    /// Zero-based nesting depth (`0` = top-level folder).
    pub depth: usize,
    /// Direct child folders sorted case-insensitively.
    pub subfolders: Vec<FolderTreeNode>,
    /// `(cache_pos, profile_idx)` pairs directly inside this folder.
    pub profile_entries: Vec<(usize, usize)>,
    /// Recursive count of hosts in this folder and all nested subfolders.
    pub total_host_count: usize,
}

/// Hierarchical view of saved SSH hosts grouped by slash-separated folder paths plus root hosts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SavedHostsFolderTree {
    pub folders: Vec<FolderTreeNode>,
    /// Ungrouped `(cache_pos, profile_idx)` entries placed directly at the root level.
    pub root_entries: Vec<(usize, usize)>,
}

impl SavedHostsFolderTree {
    #[inline]
    pub fn has_folders(&self) -> bool {
        !self.folders.is_empty()
    }
}

#[derive(Default)]
struct FolderBuilder {
    name: String,
    full_path: String,
    depth: usize,
    children: BTreeMap<String, FolderBuilder>,
    entries: Vec<(usize, usize)>,
}

impl FolderBuilder {
    fn insert(&mut self, segments: &[&str], cache_pos: usize, profile_idx: usize) {
        if let Some((&head, rest)) = segments.split_first() {
            let key = head.to_ascii_lowercase();
            let full_path = if self.full_path.is_empty() {
                head.to_string()
            } else {
                format!("{}/{head}", self.full_path)
            };
            let next_depth = if self.full_path.is_empty() {
                0
            } else {
                self.depth + 1
            };
            let child = self.children.entry(key).or_insert_with(|| FolderBuilder {
                name: head.to_string(),
                full_path,
                depth: next_depth,
                children: BTreeMap::new(),
                entries: Vec::new(),
            });
            child.insert(rest, cache_pos, profile_idx);
        } else {
            self.entries.push((cache_pos, profile_idx));
        }
    }

    fn build(self) -> FolderTreeNode {
        let mut subfolders: Vec<FolderTreeNode> = self
            .children
            .into_values()
            .map(FolderBuilder::build)
            .collect();
        subfolders.sort_by(|a, b| cmp_ascii_case_insensitive(&a.name, &b.name));
        let descendant_count: usize = subfolders.iter().map(|c| c.total_host_count).sum();
        let total_host_count = self.entries.len() + descendant_count;
        FolderTreeNode {
            full_path: self.full_path,
            name: self.name,
            depth: self.depth,
            subfolders,
            profile_entries: self.entries,
            total_host_count,
        }
    }
}

/// Builds a deterministic hierarchical folder tree from `saved_profiles` and filtered `saved_indices`.
///
/// Preserves the favorite-first & alphabetical ordering already established by `saved_indices`
/// within each folder and at the root level.
pub fn build_folder_tree(
    saved_profiles: &[Arc<SshProfile>],
    saved_indices: &[usize],
) -> SavedHostsFolderTree {
    let mut root = FolderBuilder::default();
    let mut root_entries = Vec::new();

    for (cache_pos, &profile_idx) in saved_indices.iter().enumerate() {
        let Some(profile) = saved_profiles.get(profile_idx) else {
            continue;
        };
        if let Some(norm) = normalize_optional_folder_path(profile.group.as_deref()) {
            let segs: Vec<&str> = norm.split('/').collect();
            root.insert(&segs, cache_pos, profile_idx);
        } else {
            root_entries.push((cache_pos, profile_idx));
        }
    }

    let mut folders: Vec<FolderTreeNode> = root
        .children
        .into_values()
        .map(FolderBuilder::build)
        .collect();
    folders.sort_by(|a, b| cmp_ascii_case_insensitive(&a.name, &b.name));

    SavedHostsFolderTree {
        folders,
        root_entries,
    }
}

/// Drag-and-drop payload carried while dragging a saved SSH host between nested folders.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SshHostDragPayload {
    pub profile_id: ProfileId,
    pub host_name: String,
    pub current_folder: Option<String>,
}

/// Translucent floating preview rendered while dragging a saved SSH host in the sidebar.
pub struct SshHostDragPreview {
    pub label: SharedString,
    pub folder_hint: Option<SharedString>,
    pub accent: Hsla,
    pub bg: Hsla,
    pub fg: Hsla,
    pub muted_fg: Hsla,
    pub border: Hsla,
}

impl Render for SshHostDragPreview {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let mut pill = div()
            .px(ui_rem(10.0))
            .py(ui_rem(4.0))
            .rounded(ui_rem(7.0))
            .bg(self.bg.alpha(0.94))
            .border_1()
            .border_color(self.border)
            .flex()
            .flex_row()
            .items_center()
            .gap(ui_rem(6.0))
            .child(render_icon(IconName::Server, 12.0, self.accent))
            .child(
                div()
                    .max_w(ui_rem(170.0))
                    .min_w(ui_rem(0.0))
                    .text_size(ui_rem(12.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(self.fg)
                    .whitespace_nowrap()
                    .truncate()
                    .child(self.label.clone()),
            );

        if let Some(ref hint) = self.folder_hint {
            pill = pill.child(
                div()
                    .max_w(ui_rem(96.0))
                    .min_w(ui_rem(0.0))
                    .text_size(ui_rem(10.0))
                    .text_color(self.muted_fg)
                    .whitespace_nowrap()
                    .truncate()
                    .child(hint.clone()),
            );
        }

        pill
    }
}

/// Interactive state for the keyboard-accessible "Move to folder…" Z5 modal (`OVERLAY_MOVE_TO_FOLDER`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MoveToFolderState {
    pub profile_id: Option<ProfileId>,
    pub host_name: String,
    pub current_folder: Option<String>,
    pub path_input: String,
    pub selected_index: Option<usize>,
}

impl MoveToFolderState {
    pub fn open_for_profile(&mut self, profile: &SshProfile) {
        self.profile_id = Some(profile.id.clone());
        self.host_name = profile.display_name();
        self.current_folder = normalize_optional_folder_path(profile.group.as_deref());
        self.path_input = self.current_folder.clone().unwrap_or_default();
        self.selected_index = None;
    }

    pub fn clear(&mut self) {
        self.profile_id = None;
        self.host_name.clear();
        self.current_folder = None;
        self.path_input.clear();
        self.selected_index = None;
    }

    /// Returns the normalized destination folder (`None` = Root / ungrouped).
    pub fn resolved_target_folder(&self) -> Option<String> {
        normalize_folder_path(&self.path_input)
    }
}

fn hash_folder_key(path: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in path.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

#[inline]
fn cmp_ascii_case_insensitive(a: &str, b: &str) -> Ordering {
    for (ca, cb) in a.chars().zip(b.chars()) {
        let ord = ca.to_ascii_lowercase().cmp(&cb.to_ascii_lowercase());
        if ord != Ordering::Equal {
            return ord;
        }
    }
    a.len().cmp(&b.len())
}

/// Shared rendering context passed through the recursive nested-folder tree renderer.
pub struct FolderTreeRenderCtx<'a, S = std::collections::hash_map::RandomState> {
    pub collapsed_folders: &'a HashSet<String, S>,
    pub force_expand_all: bool,
    pub theme: &'a ResolvedTheme,
    pub motion: MotionPolicy,
    pub sink: &'a HostActionSink,
}

/// Flattened visible entry in a [`SavedHostsFolderTree`] used by virtualized sidebar lists.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FlattenedFolderEntry {
    FolderHeader {
        full_path: String,
        name: String,
        depth: usize,
        total_host_count: usize,
        is_collapsed: bool,
    },
    Host {
        cache_pos: usize,
        profile_idx: usize,
        depth: usize,
        in_root: bool,
    },
}

/// Flattens visible folder headers and host entries from `tree` in exact visual traversal order
/// without allocating any GPUI elements (so off-screen hosts stay O(0) during virtualization).
pub fn flatten_folder_tree<S: std::hash::BuildHasher>(
    tree: &SavedHostsFolderTree,
    collapsed_folders: &HashSet<String, S>,
    force_expand_all: bool,
) -> Vec<FlattenedFolderEntry> {
    fn walk<S: std::hash::BuildHasher>(
        node: &FolderTreeNode,
        collapsed_folders: &HashSet<String, S>,
        force_expand_all: bool,
        out: &mut Vec<FlattenedFolderEntry>,
    ) {
        let is_collapsed = !force_expand_all && collapsed_folders.contains(&node.full_path);
        out.push(FlattenedFolderEntry::FolderHeader {
            full_path: node.full_path.clone(),
            name: node.name.clone(),
            depth: node.depth,
            total_host_count: node.total_host_count,
            is_collapsed,
        });
        if !is_collapsed {
            for child in &node.subfolders {
                walk(child, collapsed_folders, force_expand_all, out);
            }
            let child_depth = node.depth + 1;
            for &(cache_pos, profile_idx) in &node.profile_entries {
                out.push(FlattenedFolderEntry::Host {
                    cache_pos,
                    profile_idx,
                    depth: child_depth,
                    in_root: false,
                });
            }
        }
    }

    let mut out = Vec::new();
    for node in &tree.folders {
        walk(node, collapsed_folders, force_expand_all, &mut out);
    }
    for &(cache_pos, profile_idx) in &tree.root_entries {
        out.push(FlattenedFolderEntry::Host {
            cache_pos,
            profile_idx,
            depth: 0,
            in_root: true,
        });
    }
    out
}

/// Renders a single folder header row with collapse toggle and [`SshHostDragPayload`] drop target.
#[allow(
    clippy::too_many_arguments,
    reason = "folder header renderer accepts path, display name, depth, count, collapsed state, theme, motion, and sink"
)]
pub fn render_folder_header_row(
    full_path: &str,
    name: &str,
    depth: usize,
    total_host_count: usize,
    is_collapsed: bool,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &theme.components;
    let key = hash_folder_key(full_path);
    let indent_px = (depth.min(5) as f32) * 12.0;
    let chevron_deg = if is_collapsed { 0.0 } else { 90.0 };
    let folder_icon = if is_collapsed {
        IconName::Folder
    } else {
        IconName::FolderOpen
    };

    let toggle_path = full_path.to_string();
    let drop_path = full_path.to_string();
    let toggle_sink = Rc::clone(sink);
    let drop_sink = Rc::clone(sink);
    let name = SharedString::from(name.to_string());
    let count_label = total_host_count.to_string();
    let hover_bg = ct.control_hover;
    let text_color = ct.text;
    let muted_color = ct.text_muted;
    let accent = theme.accent;
    let accent_subtle = ct.accent_subtle;
    let radius_sm = ct.radius_sm;
    let hc = ct.high_contrast;

    with_hover_motion(
        ("ssh-folder-hdr-hover", key),
        true,
        &motion,
        move |hover_t| {
            div()
                .id(("ssh-folder-hdr", key))
                .mx(ui_rem(6.0))
                .pl(ui_rem(6.0 + indent_px))
                .pr(ui_rem(6.0))
                .h(ui_rem(25.0))
                .rounded(ui_rem(radius_sm))
                .bg(lerp_hsla(gpui_kit::transparent_black(), hover_bg, hover_t))
                .flex()
                .flex_row()
                .items_center()
                .gap(ui_rem(5.0))
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, window, cx| {
                    toggle_sink(
                        ACTIONS.message(SshUiMessage::ToggleFolderCollapsed(toggle_path.clone())),
                        window,
                        cx,
                    );
                })
                .drag_over::<SshHostDragPayload>(move |style, _, _, _| {
                    style.bg(accent_subtle).border_1().border_color(accent)
                })
                .on_drop::<SshHostDragPayload>(move |payload: &SshHostDragPayload, window, cx| {
                    if payload.current_folder.as_deref() != Some(drop_path.as_str()) {
                        drop_sink(
                            ACTIONS.message(SshUiMessage::MoveProfileToFolder {
                                profile_id: payload.profile_id.clone(),
                                folder: Some(drop_path.clone()),
                            }),
                            window,
                            cx,
                        );
                    }
                })
                .child(
                    Icon::new(
                        IconName::ChevronRight,
                        10.0,
                        if hc {
                            text_color
                        } else {
                            muted_color.alpha(0.68)
                        },
                    )
                    .rotate_deg(chevron_deg),
                )
                .child(render_icon(folder_icon, 13.0, accent))
                .child(
                    div()
                        .flex_1()
                        .min_w(ui_rem(0.0))
                        .text_size(ui_rem(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(text_color)
                        .whitespace_nowrap()
                        .truncate()
                        .child(name.clone()),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(ui_rem(10.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if hc {
                            text_color
                        } else {
                            muted_color.alpha(0.56)
                        })
                        .child(count_label),
                )
        },
    )
    .into_any_element()
}

/// Renders the expandable/collapsible nested folder tree (with drag-and-drop drop targets on
/// every folder header and on the root ungrouped container).
pub fn render_saved_hosts_folder_tree<F, S: std::hash::BuildHasher>(
    tree: &SavedHostsFolderTree,
    ctx: &FolderTreeRenderCtx<'_, S>,
    render_host_row: &mut F,
) -> Vec<AnyElement>
where
    F: FnMut(usize, usize, usize) -> Option<AnyElement>,
{
    let mut elements = Vec::new();
    for node in &tree.folders {
        render_folder_node(node, ctx, render_host_row, &mut elements);
    }

    if !tree.root_entries.is_empty() {
        let drop_sink = Rc::clone(ctx.sink);
        let accent = ctx.theme.accent;
        let accent_bg = ctx.theme.components.accent_subtle;
        let mut root_group = div()
            .id("ssh-saved-hosts-root-drop")
            .w_full()
            .flex()
            .flex_col()
            .gap(ui_rem(1.5))
            .rounded(ui_rem(ctx.theme.components.radius_sm))
            .drag_over::<SshHostDragPayload>(move |style, _, _, _| {
                style.bg(accent_bg).border_1().border_color(accent)
            })
            .on_drop::<SshHostDragPayload>(move |payload: &SshHostDragPayload, window, cx| {
                if payload.current_folder.is_some() {
                    drop_sink(
                        ACTIONS.message(SshUiMessage::MoveProfileToFolder {
                            profile_id: payload.profile_id.clone(),
                            folder: None,
                        }),
                        window,
                        cx,
                    );
                }
            });

        for &(cache_pos, profile_idx) in &tree.root_entries {
            if let Some(el) = render_host_row(cache_pos, profile_idx, 0) {
                root_group = root_group.child(el);
            }
        }
        elements.push(root_group.into_any_element());
    }

    elements
}

fn render_folder_node<F, S: std::hash::BuildHasher>(
    node: &FolderTreeNode,
    ctx: &FolderTreeRenderCtx<'_, S>,
    render_host_row: &mut F,
    out: &mut Vec<AnyElement>,
) where
    F: FnMut(usize, usize, usize) -> Option<AnyElement>,
{
    let is_collapsed = !ctx.force_expand_all && ctx.collapsed_folders.contains(&node.full_path);
    out.push(render_folder_header_row(
        &node.full_path,
        &node.name,
        node.depth,
        node.total_host_count,
        is_collapsed,
        ctx.theme,
        ctx.motion,
        ctx.sink,
    ));

    if !is_collapsed {
        for child in &node.subfolders {
            render_folder_node(child, ctx, render_host_row, out);
        }
        let child_depth = node.depth + 1;
        for &(cache_pos, profile_idx) in &node.profile_entries {
            if let Some(el) = render_host_row(cache_pos, profile_idx, child_depth) {
                out.push(el);
            }
        }
    }
}

/// Renders the keyboard-accessible "Move to folder…" Z5 modal (`OVERLAY_MOVE_TO_FOLDER`).
pub fn render_move_to_folder_modal(
    ui_state: &SshUiState,
    saved_profiles: &[Arc<SshProfile>],
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme;
    let ct = &theme.components;
    let motion = view.effective_motion();
    let state = &ui_state.move_to_folder;
    let existing_folders = collect_all_folder_paths(saved_profiles);
    let normalized_preview = state.resolved_target_folder();

    let (anchor, cursor) = ui_state.input_selection(SshInputFocus::MoveFolderPath);
    let focus_sink = Rc::clone(sink);
    let sel_sink = Rc::clone(sink);
    let path_input = TextInput::new("ssh-move-folder-input", state.path_input.clone(), ct)
        .selection(anchor, cursor)
        .placeholder(view.msg(SshKey::MoveFolderPlaceholder))
        .focused(ui_state.focused_input == Some(SshInputFocus::MoveFolderPath))
        .size(ControlSize::Md)
        .motion(motion)
        .on_focus(move |window, cx| {
            focus_sink(
                ACTIONS.message(SshUiMessage::FocusInput(Some(
                    SshInputFocus::MoveFolderPath,
                ))),
                window,
                cx,
            );
        })
        .on_selection_change(move |anchor, cursor, window, cx| {
            sel_sink(
                ACTIONS.message(SshUiMessage::SetInputSelection {
                    focus: SshInputFocus::MoveFolderPath,
                    anchor,
                    cursor,
                }),
                window,
                cx,
            );
        });

    let preview_row = div()
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .gap(ui_rem(6.0))
        .child(
            div()
                .text_size(ui_rem(11.0))
                .text_color(ct.text_muted)
                .child(view.msg(SshKey::MoveFolderDestinationLabel)),
        )
        .child(
            Badge::new(
                normalized_preview.clone().map_or_else(
                    || view.msg(SshKey::MoveFolderRootOption),
                    SharedString::from,
                ),
                ct,
            )
            .tone(Tone::Accent),
        );

    let total_options = 1 + existing_folders.len();
    let existing_folders_rc = Rc::new(existing_folders);
    let root_label = view.msg(SshKey::MoveFolderRootOption);
    let selected_index = state.selected_index;
    let normalized_preview_rc = Rc::new(normalized_preview);
    let comp_copy = *ct;
    let list_sink = Rc::clone(sink);

    let folder_list = VirtualList::uniform_measured_item(
        "ssh-move-folder-suggestions",
        total_options,
        move |opt_idx, _, _| {
            if opt_idx == 0 {
                let root_selected = selected_index == Some(0)
                    || (selected_index.is_none() && normalized_preview_rc.is_none());
                let root_sink = Rc::clone(&list_sink);
                return ListRow::new("ssh-move-folder-opt-root", root_label.clone(), &comp_copy)
                    .icon(IconName::Server)
                    .selected(root_selected)
                    .compact(true)
                    .motion(motion)
                    .on_click(move |window, cx| {
                        root_sink(
                            ACTIONS.message(SshUiMessage::SelectMoveToFolderTarget(None)),
                            window,
                            cx,
                        );
                    })
                    .into_any_element();
            }
            let Some(folder) = existing_folders_rc.get(opt_idx - 1) else {
                return div().into_any_element();
            };
            let is_selected = selected_index == Some(opt_idx)
                || (selected_index.is_none()
                    && normalized_preview_rc.as_deref() == Some(folder.as_str()));
            let pick_sink = Rc::clone(&list_sink);
            let folder_val = folder.clone();
            ListRow::new(("ssh-move-folder-opt", opt_idx), folder.clone(), &comp_copy)
                .icon(IconName::Folder)
                .selected(is_selected)
                .compact(true)
                .motion(motion)
                .on_click(move |window, cx| {
                    pick_sink(
                        ACTIONS.message(SshUiMessage::SelectMoveToFolderTarget(Some(
                            folder_val.clone(),
                        ))),
                        window,
                        cx,
                    );
                })
                .into_any_element()
        },
    )
    .sizing_behavior(ListSizingBehavior::Infer)
    .row_gap(ui_rem(2.0))
    .motion(motion)
    .w_full()
    .max_h(ui_rem(220.0));

    let cancel_sink = Rc::clone(sink);
    let confirm_sink = Rc::clone(sink);
    let dismiss_sink = Rc::clone(sink);

    let footer = div()
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(ui_rem(8.0))
        .child(
            div()
                .flex_1()
                .min_w(ui_rem(0.0))
                .text_size(ui_rem(10.5))
                .text_color(ct.text_muted)
                .truncate()
                .child(view.msg(SshKey::MoveFolderKeyboardHint)),
        )
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .flex_row()
                .items_center()
                .gap(ui_rem(6.0))
                .child(
                    Button::new(
                        "ssh-move-folder-cancel",
                        view.msg(CoreKey::CommonCancel),
                        ct,
                    )
                    .variant(ButtonVariant::Ghost)
                    .size(ControlSize::Sm)
                    .motion(motion)
                    .on_click(move |window, cx| {
                        cancel_sink(ACTIONS.message(SshUiMessage::CloseMoveToFolder), window, cx);
                    }),
                )
                .child(
                    Button::new(
                        "ssh-move-folder-confirm",
                        view.msg(SshKey::MoveFolderConfirm),
                        ct,
                    )
                    .variant(ButtonVariant::Primary)
                    .size(ControlSize::Sm)
                    .motion(motion)
                    .on_click(move |window, cx| {
                        confirm_sink(
                            ACTIONS.message(SshUiMessage::ConfirmMoveToFolder),
                            window,
                            cx,
                        );
                    }),
                ),
        );

    let subtitle = view.fmt(SshKey::move_folder_subtitle(&state.host_name));
    let body = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(10.0))
        .child(path_input)
        .child(preview_row)
        .child(Divider::horizontal(ct))
        // Wrap `ListSizingBehavior::Infer` + `max_h(...)` VirtualList so Taffy inside the
        // scrollable modal body respects `max_h` without inflating phantom blank height.
        .child(div().w_full().min_w(ui_rem(0.0)).child(folder_list));

    let exiting = view
        .active_overlay
        .is_none_or(|id| id.as_str() != crate::OVERLAY_MOVE_TO_FOLDER);

    let mut modal = Modal::new("ssh-move-folder-modal", ct)
        .title(view.msg(SshKey::MoveFolderTitle))
        .subtitle(subtitle)
        .icon(IconName::Folder)
        .width(420.0)
        .max_height(460.0)
        .scrollable(true)
        .close_icon(IconName::Close)
        .close_tooltip(view.msg(SshKey::TooltipClose))
        .motion(motion)
        .child(body)
        .footer(footer);

    if !exiting {
        modal = modal.on_dismiss(move |window, cx| {
            dismiss_sink(HostAction::CloseOverlay, window, cx);
            dismiss_sink(ACTIONS.message(SshUiMessage::CloseMoveToFolder), window, cx);
        });
    }

    let mut wrapper = div().id("ssh-move-folder-scrim").absolute().inset_0();
    if !exiting {
        wrapper = wrapper
            .occlude()
            .cursor_default()
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation());
    }
    wrapper
        .child(modal.interactive(!exiting))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_and_migrates_flat_and_nested_folder_paths() {
        // Legacy single-level flat group stays backward compatible
        assert_eq!(normalize_folder_path("Prod"), Some("Prod".to_string()));
        assert_eq!(normalize_folder_path("  Prod  "), Some("Prod".to_string()));

        // Nested slash-separated & mixed backslash/duplicate-slash paths normalize cleanly
        assert_eq!(
            normalize_folder_path("Prod/EU/DB"),
            Some("Prod/EU/DB".to_string())
        );
        assert_eq!(
            normalize_folder_path("\\Prod\\\\EU/"),
            Some("Prod/EU".to_string())
        );
        assert_eq!(
            normalize_folder_path(" / Prod /  EU // DB / "),
            Some("Prod/EU/DB".to_string())
        );

        // Blank / slash-only paths normalize to None
        assert_eq!(normalize_folder_path(""), None);
        assert_eq!(normalize_folder_path("   "), None);
        assert_eq!(normalize_folder_path("///\\\\"), None);

        // Control chars stripped and depth capped at MAX_FOLDER_DEPTH
        assert_eq!(
            normalize_folder_path("Prod\0/EU\n/DB"),
            Some("Prod/EU/DB".to_string())
        );
        let deep = (0..20)
            .map(|i| format!("L{i}"))
            .collect::<Vec<_>>()
            .join("/");
        let normalized_deep = normalize_folder_path(&deep).unwrap();
        assert_eq!(normalized_deep.split('/').count(), MAX_FOLDER_DEPTH);

        // Profile migration helper
        let mut p = SshProfile::new("db-1", "10.0.0.1", "root");
        p.group = Some("\\Prod\\\\EU/".to_string());
        assert!(migrate_profile_group(&mut p));
        assert_eq!(p.group.as_deref(), Some("Prod/EU"));
        assert!(!migrate_profile_group(&mut p));

        assert_eq!(
            folder_ancestors("Prod/EU/DB"),
            vec!["Prod", "Prod/EU", "Prod/EU/DB"]
        );
        assert_eq!(folder_leaf_name("Prod/EU/DB"), "DB");
    }

    #[test]
    fn builds_nested_folder_tree_with_recursive_counts_and_root_entries() {
        let mut p_root = SshProfile::new("bastion", "10.0.0.1", "ops");
        p_root.group = None;

        let mut p_eu_db = SshProfile::new("eu-db-1", "10.0.1.2", "ops");
        p_eu_db.group = Some("Prod/EU/DB".to_string());

        let mut p_eu_app = SshProfile::new("eu-app-1", "10.0.1.3", "ops");
        p_eu_app.group = Some("\\Prod\\\\EU/".to_string());

        let mut p_us = SshProfile::new("us-web-1", "10.0.2.4", "ops");
        p_us.group = Some("Prod/US".to_string());

        let mut p_dev = SshProfile::new("dev-box", "10.0.3.5", "dev");
        p_dev.group = Some("Dev".to_string());

        let profiles: Vec<Arc<SshProfile>> = [p_root, p_eu_db, p_eu_app, p_us, p_dev]
            .into_iter()
            .map(Arc::new)
            .collect();
        let indices = [0, 1, 2, 3, 4];

        let tree = build_folder_tree(&profiles, &indices);
        assert_eq!(tree.root_entries, vec![(0, 0)]);
        assert_eq!(tree.folders.len(), 2);
        // Sorted case-insensitively: Dev, Prod
        assert_eq!(tree.folders[0].full_path, "Dev");
        assert_eq!(tree.folders[0].total_host_count, 1);
        assert_eq!(tree.folders[0].depth, 0);

        let prod = &tree.folders[1];
        assert_eq!(prod.full_path, "Prod");
        assert_eq!(prod.total_host_count, 3);
        assert_eq!(prod.subfolders.len(), 2);

        let eu = &prod.subfolders[0];
        assert_eq!(eu.full_path, "Prod/EU");
        assert_eq!(eu.depth, 1);
        assert_eq!(eu.total_host_count, 2);
        assert_eq!(eu.profile_entries, vec![(2, 2)]);
        assert_eq!(eu.subfolders.len(), 1);

        let db = &eu.subfolders[0];
        assert_eq!(db.full_path, "Prod/EU/DB");
        assert_eq!(db.depth, 2);
        assert_eq!(db.total_host_count, 1);
        assert_eq!(db.profile_entries, vec![(1, 1)]);

        let all_paths = collect_all_folder_paths(&profiles);
        assert_eq!(
            all_paths,
            vec!["Dev", "Prod", "Prod/EU", "Prod/EU/DB", "Prod/US"]
        );
    }
}
