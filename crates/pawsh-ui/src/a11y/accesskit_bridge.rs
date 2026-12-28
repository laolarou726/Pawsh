//! Pure-Rust AccessKit (`accesskit 0.24`, re-exported via `gpui_kit::accesskit`) bridge
//! mirroring Pawsh's semantic [`A11yTree`], [`TerminalA11yAdapter`], and live announcements into
//! live `accesskit::TreeUpdate` snapshots (both full initial trees and incremental diffs),
//! translating incoming `accesskit::ActionRequest`s back into typed Pawsh actions, and
//! populating GPUI 0.3's live per-window `A11ySubtreeBuilder` for terminal text runs.

use crate::a11y::terminal_adapter::{
    A11yAnnouncement, TerminalA11yAdapter, TerminalCursorA11ySummary, TerminalTextIndex,
};
use crate::a11y::tree::{
    A11yBounds, A11yLivePoliteness, A11yNode, A11yNodeId, A11yRole, A11yState, A11yTree,
    A11yTreeUpdate,
};
use gpui_kit::accesskit::{
    Action as AkAction, ActionData as AkActionData, ActionRequest as AkActionRequest,
    Live as AkLive, Node as AkNode, NodeId as AkNodeId, Orientation as AkOrientation,
    Rect as AkRect, Role as AkRole, TextDirection as AkTextDirection,
    TextPosition as AkTextPosition, TextSelection as AkTextSelection, Toggled as AkToggled,
    Tree as AkTree, TreeId as AkTreeId, TreeUpdate as AkTreeUpdate,
};
use std::collections::{HashMap, HashSet, VecDeque};

/// High-bit namespace bit for synthetic `Role::TextRun` line children beneath a `Role::Terminal`.
///
/// Bit 63 (`1 << 63`) is disjoint from static Pawsh chrome/modal IDs (`1..=10_000`) and from
/// `PANE_NODE_NAMESPACE` (`1 << 60`).
const TERMINAL_TEXT_RUN_BIT: u64 = 1 << 63;

/// Reserved synthetic node ID for the window-scoped live-region announcement child mounted under
/// the root `Role::Window` node so screen readers consuming AccessKit `TreeUpdate` receive
/// polite and assertive terminal/workbench announcements.
pub const ACCESSKIT_LIVE_REGION_NODE_ID: AkNodeId = AkNodeId((1 << 62) | 1);

/// Maximum number of queued incoming AccessKit action requests retained in [`AccessKitBridge`].
const MAX_PENDING_ACTIONS: usize = 64;

/// Maximum number of terminal lines exposed as synthetic `Role::TextRun` nodes per update.
const MAX_TERMINAL_TEXT_RUN_ROWS: usize = 512;

/// Semantic accessibility actions supported by Pawsh nodes and bidirectionally mapped to
/// [`accesskit::Action`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum A11yAction {
    Click,
    Focus,
    Blur,
    Expand,
    Collapse,
    ScrollUp,
    ScrollDown,
    ScrollLeft,
    ScrollRight,
    ScrollIntoView,
    Increment,
    Decrement,
    ShowContextMenu,
    SetValue(String),
    ReplaceSelectedText(String),
    SetTextSelection {
        anchor_offset: usize,
        focus_offset: usize,
    },
}

impl A11yAction {
    /// Returns the corresponding [`accesskit::Action`] tag.
    #[inline]
    #[must_use]
    pub const fn to_accesskit(&self) -> AkAction {
        match self {
            Self::Click => AkAction::Click,
            Self::Focus => AkAction::Focus,
            Self::Blur => AkAction::Blur,
            Self::Expand => AkAction::Expand,
            Self::Collapse => AkAction::Collapse,
            Self::ScrollUp => AkAction::ScrollUp,
            Self::ScrollDown => AkAction::ScrollDown,
            Self::ScrollLeft => AkAction::ScrollLeft,
            Self::ScrollRight => AkAction::ScrollRight,
            Self::ScrollIntoView => AkAction::ScrollIntoView,
            Self::Increment => AkAction::Increment,
            Self::Decrement => AkAction::Decrement,
            Self::ShowContextMenu => AkAction::ShowContextMenu,
            Self::SetValue(_) => AkAction::SetValue,
            Self::ReplaceSelectedText(_) => AkAction::ReplaceSelectedText,
            Self::SetTextSelection { .. } => AkAction::SetTextSelection,
        }
    }
}

/// Decoded assistive-technology action request targeting a Pawsh [`A11yNodeId`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PawshA11yActionRequest {
    pub target_node: A11yNodeId,
    pub action: A11yAction,
    /// When `action` is [`A11yAction::SetTextSelection`] targeting a terminal viewport, carries
    /// the resolved `((anchor_row, anchor_col), (focus_row, focus_col))` viewport coordinates.
    pub terminal_selection_cells: Option<((usize, usize), (usize, usize))>,
}

/// Converts a Pawsh [`A11yNodeId`] into its deterministic [`accesskit::NodeId`].
#[inline]
#[must_use]
pub const fn to_accesskit_node_id(id: A11yNodeId) -> AkNodeId {
    AkNodeId(id.raw())
}

/// Converts an [`accesskit::NodeId`] back into a Pawsh [`A11yNodeId`] when it refers to a
/// non-synthetic Pawsh tree node.
#[inline]
#[must_use]
pub const fn from_accesskit_node_id(id: AkNodeId) -> Option<A11yNodeId> {
    if id.0 == 0 || (id.0 & TERMINAL_TEXT_RUN_BIT) != 0 || id.0 == ACCESSKIT_LIVE_REGION_NODE_ID.0 {
        None
    } else {
        A11yNodeId::from_raw(id.0)
    }
}

/// Derives a stable, collision-free synthetic [`accesskit::NodeId`] for viewport line `row`
/// inside `terminal_node_id`.
#[inline]
#[must_use]
pub const fn terminal_line_node_id(terminal_node_id: A11yNodeId, row: usize) -> AkNodeId {
    let low_term = terminal_node_id.raw() & 0x0000_FFFF_FFFF;
    let low_row = (row as u64) & 0x0000_FFFF;
    AkNodeId(TERMINAL_TEXT_RUN_BIT | (low_term << 16) | low_row)
}

/// Decodes a synthetic terminal `Role::TextRun` [`accesskit::NodeId`] into its 0-based `row`
/// index if it belongs to `terminal_node_id`.
#[inline]
#[must_use]
pub fn decode_terminal_line_row(terminal_node_id: A11yNodeId, id: AkNodeId) -> Option<usize> {
    if (id.0 & TERMINAL_TEXT_RUN_BIT) == 0 {
        return None;
    }
    let expected_term = terminal_node_id.raw() & 0x0000_FFFF_FFFF;
    let encoded_term = (id.0 >> 16) & 0x0000_FFFF_FFFF;
    if encoded_term != expected_term {
        return None;
    }
    usize::try_from(id.0 & 0x0000_FFFF).ok()
}

/// Maps every Pawsh [`A11yRole`] to its canonical [`accesskit::Role`].
#[inline]
#[must_use]
pub const fn map_role(role: A11yRole) -> AkRole {
    match role {
        A11yRole::Window => AkRole::Window,
        A11yRole::Terminal => AkRole::Terminal,
        A11yRole::Document => AkRole::Document,
        A11yRole::Dialog => AkRole::Dialog,
        A11yRole::Navigation => AkRole::Navigation,
        A11yRole::Toolbar => AkRole::Toolbar,
        A11yRole::TabList => AkRole::TabList,
        A11yRole::Tab => AkRole::Tab,
        A11yRole::Button => AkRole::Button,
        A11yRole::TextField => AkRole::TextInput,
        A11yRole::Checkbox => AkRole::CheckBox,
        A11yRole::List => AkRole::List,
        A11yRole::ListItem => AkRole::ListItem,
        A11yRole::Status | A11yRole::LiveRegion => AkRole::Status,
        A11yRole::Alert => AkRole::Alert,
        A11yRole::Region => AkRole::Region,
    }
}

/// Maps [`A11yLivePoliteness`] to [`accesskit::Live`].
#[inline]
#[must_use]
pub const fn map_live_politeness(politeness: A11yLivePoliteness) -> AkLive {
    match politeness {
        A11yLivePoliteness::Off => AkLive::Off,
        A11yLivePoliteness::Polite => AkLive::Polite,
        A11yLivePoliteness::Assertive => AkLive::Assertive,
    }
}

/// Maps non-empty [`A11yBounds`] into an [`accesskit::Rect`].
#[inline]
#[must_use]
pub fn map_bounds(bounds: A11yBounds) -> Option<AkRect> {
    if bounds.is_empty()
        || !bounds.x.is_finite()
        || !bounds.y.is_finite()
        || !bounds.width.is_finite()
        || !bounds.height.is_finite()
    {
        return None;
    }
    let x0 = f64::from(bounds.x);
    let y0 = f64::from(bounds.y);
    Some(AkRect {
        x0,
        y0,
        x1: x0 + f64::from(bounds.width),
        y1: y0 + f64::from(bounds.height),
    })
}

/// Computes AccessKit-compliant UTF-8 byte `character_lengths` and sorted `word_starts`
/// for a single `Role::TextRun` string slice.
///
/// Every UTF-8 Unicode scalar occupies `1..=4` bytes, so the sum of `character_lengths`
/// ALWAYS equals `text.len()` in bytes as required by AccessKit's `Node::character_lengths` invariant.
#[must_use]
pub fn compute_text_run_metrics(text: &str) -> (Vec<u8>, Vec<u8>) {
    let mut char_lengths = Vec::new();
    let mut word_starts = Vec::new();
    let mut prev_ws = true;
    for (idx, ch) in text.chars().enumerate() {
        let byte_len = u8::try_from(ch.len_utf8()).unwrap_or(1);
        char_lengths.push(byte_len);
        let is_ws = ch.is_whitespace();
        if !is_ws
            && prev_ws
            && let Ok(ws_idx) = u8::try_from(idx)
        {
            word_starts.push(ws_idx);
        }
        prev_ws = is_ws;
    }
    (char_lengths, word_starts)
}

/// Computes the AccessKit `Role::TextRun` value string for viewport row `row_idx` out of `total_rows`.
#[must_use]
fn row_run_value(line: &str, row_idx: usize, total_rows: usize) -> String {
    if row_idx + 1 < total_rows {
        let mut s = String::with_capacity(line.len() + 1);
        s.push_str(line);
        s.push('\n');
        s
    } else {
        line.to_string()
    }
}

/// Builds a single AccessKit `Role::TextRun` node for a terminal viewport row.
#[must_use]
fn build_terminal_line_run_node(
    line_text: &str,
    row_idx: usize,
    total_rows: usize,
    terminal_bounds: A11yBounds,
) -> AkNode {
    let run_value = row_run_value(line_text, row_idx, total_rows);
    let (char_lengths, word_starts) = compute_text_run_metrics(&run_value);

    let mut run = AkNode::new(AkRole::TextRun);
    run.set_value(run_value);
    run.set_text_direction(AkTextDirection::LeftToRight);
    run.set_character_lengths(char_lengths);
    if !word_starts.is_empty() {
        run.set_word_starts(word_starts);
    }
    if row_idx + 1 < total_rows {
        run.set_is_line_breaking_object();
    }
    if !terminal_bounds.is_empty() && total_rows > 0 {
        let row_h = f64::from(terminal_bounds.height) / (total_rows as f64);
        let y0 = f64::from(terminal_bounds.y) + (row_idx as f64) * row_h;
        run.set_bounds(AkRect {
            x0: f64::from(terminal_bounds.x),
            y0,
            x1: f64::from(terminal_bounds.x) + f64::from(terminal_bounds.width),
            y1: y0 + row_h,
        });
    }
    run
}

/// Computes the AccessKit [`accesskit::TextSelection`] (either active selection range or
/// degenerate caret position) over the synthetic `Role::TextRun` children of a terminal node.
#[must_use]
fn build_terminal_text_selection(
    terminal_id: A11yNodeId,
    index: &TerminalTextIndex,
    summary: &TerminalCursorA11ySummary,
    line_node_ids: &[AkNodeId],
) -> Option<AkTextSelection> {
    if line_node_ids.is_empty() {
        return None;
    }
    let char_index_in_row = |row: usize, global_char_offset: usize| -> usize {
        let row_range = index.line_char_range(row).unwrap_or(0..0);
        let rel = global_char_offset.saturating_sub(row_range.start);
        let line_chars = index.line_text(row).map_or(0, |l| l.chars().count());
        rel.min(line_chars)
    };

    if let Some(ref sel_range) = summary.selection_range_char
        && let Some((start_row, _)) = index.char_offset_to_cell(sel_range.start)
        && let Some((end_row, _)) = index.char_offset_to_cell(sel_range.end)
    {
        let a_row = start_row.min(line_node_ids.len() - 1);
        let f_row = end_row.min(line_node_ids.len() - 1);
        let anchor = AkTextPosition {
            node: line_node_ids[a_row],
            character_index: char_index_in_row(a_row, sel_range.start),
        };
        let focus = AkTextPosition {
            node: line_node_ids[f_row],
            character_index: char_index_in_row(f_row, sel_range.end),
        };
        return Some(AkTextSelection { anchor, focus });
    }

    let caret_row = summary.row.min(line_node_ids.len() - 1);
    let caret_pos = AkTextPosition {
        node: line_node_ids[caret_row],
        character_index: char_index_in_row(caret_row, summary.char_offset),
    };
    let _ = terminal_id;
    Some(AkTextSelection {
        anchor: caret_pos,
        focus: caret_pos,
    })
}

/// Translates a single [`A11yNode`] into an [`accesskit::Node`], optionally synthesizing
/// `Role::TextRun` children and `TextSelection` when `node.role == A11yRole::Terminal`.
#[must_use]
pub fn convert_node(
    node: &A11yNode,
    terminal_index: Option<&TerminalTextIndex>,
    cursor_summary: Option<&TerminalCursorA11ySummary>,
    extra_children: &[AkNodeId],
) -> (AkNode, Vec<(AkNodeId, AkNode)>) {
    let role = map_role(node.role);
    let mut ak = AkNode::new(role);

    ak.set_author_id(format!("pawsh.node.{}", node.id.raw()));
    if !node.label.is_empty() {
        ak.set_label(node.label.clone());
    }
    if let Some(ref desc) = node.description
        && !desc.is_empty()
    {
        ak.set_description(desc.clone());
    }
    if let Some(ref shortcut) = node.shortcut
        && !shortcut.is_empty()
    {
        ak.set_keyboard_shortcut(shortcut.clone());
    }
    if let Some(rect) = map_bounds(node.bounds) {
        ak.set_bounds(rect);
    }

    apply_state_and_actions(&mut ak, node.role, node.state);

    match node.role {
        A11yRole::Toolbar | A11yRole::TabList => ak.set_orientation(AkOrientation::Horizontal),
        A11yRole::List => ak.set_orientation(AkOrientation::Vertical),
        _ => {}
    }

    if node.live != A11yLivePoliteness::Off {
        ak.set_live(map_live_politeness(node.live));
        if matches!(node.role, A11yRole::Alert | A11yRole::LiveRegion) {
            ak.set_live_atomic();
        }
    }

    let mut children: Vec<AkNodeId> = node
        .children
        .iter()
        .copied()
        .map(to_accesskit_node_id)
        .collect();
    children.extend_from_slice(extra_children);

    let mut synthetic_nodes = Vec::new();
    if node.role == A11yRole::Terminal {
        if let Some(index) = terminal_index {
            let row_count = index.rows().min(MAX_TERMINAL_TEXT_RUN_ROWS);
            let mut run_ids = Vec::with_capacity(row_count);
            for row_idx in 0..row_count {
                let line = index.line_text(row_idx).unwrap_or_default();
                let run_id = terminal_line_node_id(node.id, row_idx);
                let run_node = build_terminal_line_run_node(line, row_idx, row_count, node.bounds);
                run_ids.push(run_id);
                children.push(run_id);
                synthetic_nodes.push((run_id, run_node));
            }
            if let Some(summary) = cursor_summary
                && let Some(sel) = build_terminal_text_selection(node.id, index, summary, &run_ids)
            {
                ak.set_text_selection(sel);
            }
        } else if let Some(ref text_val) = node.value {
            // Fallback when only `node.value` is populated on a terminal node without a live index.
            let lines: Vec<&str> = text_val
                .split('\n')
                .take(MAX_TERMINAL_TEXT_RUN_ROWS)
                .collect();
            let row_count = lines.len();
            for (row_idx, line) in lines.into_iter().enumerate() {
                let run_id = terminal_line_node_id(node.id, row_idx);
                let run_node = build_terminal_line_run_node(line, row_idx, row_count, node.bounds);
                children.push(run_id);
                synthetic_nodes.push((run_id, run_node));
            }
        }
    } else if let Some(ref val) = node.value {
        ak.set_value(val.clone());
    }

    if !children.is_empty() {
        ak.set_children(children);
    }

    (ak, synthetic_nodes)
}

fn apply_state_and_actions(ak: &mut AkNode, role: A11yRole, state: A11yState) {
    if state.disabled {
        ak.set_disabled();
    }
    if state.modal {
        ak.set_modal();
    }
    if state.busy {
        ak.set_busy();
    }
    if state.selected {
        ak.set_selected(true);
    } else if matches!(role, A11yRole::Tab) {
        ak.set_selected(false);
    }
    if let Some(expanded) = state.expanded {
        ak.set_expanded(expanded);
        if !state.disabled {
            if expanded {
                ak.add_action(AkAction::Collapse);
            } else {
                ak.add_action(AkAction::Expand);
            }
        }
    }
    if let Some(checked) = state.checked {
        ak.set_toggled(AkToggled::from(checked));
    }

    if !state.disabled {
        if role.is_interactive() {
            ak.add_action(AkAction::Focus);
        }
        match role {
            A11yRole::Button | A11yRole::Tab | A11yRole::Checkbox | A11yRole::ListItem => {
                ak.add_action(AkAction::Click);
            }
            A11yRole::TextField => {
                ak.add_action(AkAction::SetValue);
                ak.add_action(AkAction::ReplaceSelectedText);
                ak.add_action(AkAction::SetTextSelection);
            }
            A11yRole::Terminal => {
                ak.add_action(AkAction::SetTextSelection);
                ak.add_action(AkAction::ScrollUp);
                ak.add_action(AkAction::ScrollDown);
                ak.add_action(AkAction::ShowContextMenu);
            }
            _ => {}
        }
    }
}

/// Populates synthetic `Role::TextRun` children, `TextSelection`, and live-region metadata directly
/// inside GPUI 0.3's live [`gpui_kit::A11ySubtreeBuilder`] for a `TerminalPaneView` element.
///
/// Called only when `window.is_a11y_active()` is `true`, keeping the inactive hot path at zero cost.
pub fn populate_gpui_terminal_subtree(
    builder: &mut gpui_kit::A11ySubtreeBuilder<'_>,
    index: &TerminalTextIndex,
    cursor_summary: Option<&TerminalCursorA11ySummary>,
    bounds: A11yBounds,
) {
    let row_count = index.rows().min(MAX_TERMINAL_TEXT_RUN_ROWS);
    let mut run_ids = Vec::with_capacity(row_count);

    for row_idx in 0..row_count {
        let line = index.line_text(row_idx).unwrap_or_default();
        let run_id = builder.synthetic_node_id(("term-row", row_idx));
        let run_node = build_terminal_line_run_node(line, row_idx, row_count, bounds);
        if builder.push_child(run_id, run_node) {
            run_ids.push(run_id);
        }
    }

    let parent = builder.parent_node();
    parent.set_live(AkLive::Polite);
    parent.add_action(AkAction::Focus);
    parent.add_action(AkAction::SetTextSelection);
    parent.add_action(AkAction::ScrollUp);
    parent.add_action(AkAction::ScrollDown);
    if let Some(summary) = cursor_summary {
        if !summary.summary_text.is_empty() {
            parent.set_description(summary.summary_text.clone());
        }
        if let Some(sel) = build_terminal_text_selection(A11yNodeId::ROOT, index, summary, &run_ids)
        {
            parent.set_text_selection(sel);
        }
    }
}

/// Builds the dedicated synthetic live-region [`accesskit::Node`] mounted beneath the root window.
#[must_use]
fn build_live_region_node(announcement: Option<&A11yAnnouncement>) -> AkNode {
    let role = match announcement.map(|a| a.politeness) {
        Some(A11yLivePoliteness::Assertive) => AkRole::Alert,
        _ => AkRole::Status,
    };
    let mut live_node = AkNode::new(role);
    live_node.set_author_id("pawsh.live_region");
    live_node.set_live_atomic();
    if let Some(ann) = announcement {
        live_node.set_live(map_live_politeness(ann.politeness));
        live_node.set_label(ann.message.clone());
        live_node.set_value(ann.message.clone());
    } else {
        live_node.set_live(AkLive::Polite);
    }
    live_node
}

/// Stateful pure-Rust AccessKit bridge synchronizing Pawsh's [`A11yTree`], [`TerminalA11yAdapter`],
/// live announcements, and incoming [`accesskit::ActionRequest`]s into valid AccessKit updates.
#[derive(Clone, Debug)]
pub struct AccessKitBridge {
    toolkit_name: String,
    toolkit_version: String,
    initialized: bool,
    last_revision: u64,
    last_announcement: Option<A11yAnnouncement>,
    /// Tracks which terminal nodes currently own synthetic `Role::TextRun` children.
    terminal_runs: HashMap<A11yNodeId, Vec<AkNodeId>>,
    pending_actions: VecDeque<PawshA11yActionRequest>,
}

impl Default for AccessKitBridge {
    fn default() -> Self {
        Self::new("Pawsh", env!("CARGO_PKG_VERSION"))
    }
}

impl AccessKitBridge {
    /// Creates a new [`AccessKitBridge`] tagged with `toolkit_name` and `toolkit_version`.
    #[must_use]
    pub fn new(toolkit_name: impl Into<String>, toolkit_version: impl Into<String>) -> Self {
        Self {
            toolkit_name: toolkit_name.into(),
            toolkit_version: toolkit_version.into(),
            initialized: false,
            last_revision: 0,
            last_announcement: None,
            terminal_runs: HashMap::new(),
            pending_actions: VecDeque::new(),
        }
    }

    /// Returns `true` after [`Self::build_initial_tree`] has produced an initial tree snapshot.
    #[inline]
    #[must_use]
    pub const fn is_initialized(&self) -> bool {
        self.initialized
    }

    /// Resets incremental diff state (e.g. on AccessKit `DeactivationHandler` teardown).
    pub fn deactivate(&mut self) {
        self.initialized = false;
        self.last_revision = 0;
        self.terminal_runs.clear();
    }

    /// Builds a complete initial [`accesskit::TreeUpdate`] containing `tree: Some(Tree)` and every
    /// reachable node in `tree` (plus synthetic terminal `Role::TextRun` children and live region).
    #[must_use]
    pub fn build_initial_tree(
        &mut self,
        tree: &A11yTree,
        terminal: Option<&TerminalA11yAdapter>,
        announcement: Option<&A11yAnnouncement>,
    ) -> AkTreeUpdate {
        self.terminal_runs.clear();
        if let Some(ann) = announcement {
            self.last_announcement = Some(ann.clone());
        }

        let root_id = to_accesskit_node_id(tree.root());
        let mut ak_nodes = Vec::with_capacity(tree.len() + 1);
        let active_terminal = select_active_terminal_node(tree);

        for node_id in tree.preorder_ids() {
            let Some(node) = tree.node(node_id) else {
                continue;
            };
            let is_root = node_id == tree.root();
            let extra = if is_root {
                &[ACCESSKIT_LIVE_REGION_NODE_ID][..]
            } else {
                &[][..]
            };
            let (t_idx, t_sum) =
                if node.role == A11yRole::Terminal && active_terminal == Some(node_id) {
                    (
                        terminal.and_then(TerminalA11yAdapter::text_index),
                        terminal.and_then(TerminalA11yAdapter::cursor_summary),
                    )
                } else {
                    (None, None)
                };

            let (ak_node, synthetics) = convert_node(node, t_idx, t_sum, extra);
            if !synthetics.is_empty() {
                self.terminal_runs
                    .insert(node_id, synthetics.iter().map(|(id, _)| *id).collect());
            }
            ak_nodes.push((to_accesskit_node_id(node_id), ak_node));
            ak_nodes.extend(synthetics);
        }

        ak_nodes.push((
            ACCESSKIT_LIVE_REGION_NODE_ID,
            build_live_region_node(self.last_announcement.as_ref()),
        ));

        let focus = tree
            .focus()
            .filter(|id| tree.node(*id).is_some())
            .map_or(root_id, to_accesskit_node_id);

        self.initialized = true;
        self.last_revision = tree.revision();

        let mut ak_tree = AkTree::new(root_id);
        ak_tree.toolkit_name = Some(self.toolkit_name.clone());
        ak_tree.toolkit_version = Some(self.toolkit_version.clone());

        AkTreeUpdate {
            nodes: ak_nodes,
            tree: Some(ak_tree),
            tree_id: AkTreeId::ROOT,
            focus,
        }
    }

    /// Builds a minimal incremental [`accesskit::TreeUpdate`] from a Pawsh [`A11yTreeUpdate`],
    /// automatically falling back to [`Self::build_initial_tree`] if not yet initialized.
    #[must_use]
    pub fn build_incremental_update(
        &mut self,
        tree: &A11yTree,
        update: &A11yTreeUpdate,
        terminal: Option<&TerminalA11yAdapter>,
        announcement: Option<&A11yAnnouncement>,
    ) -> Option<AkTreeUpdate> {
        if !self.initialized {
            return Some(self.build_initial_tree(tree, terminal, announcement));
        }

        let announcement_changed =
            announcement.is_some_and(|a| self.last_announcement.as_ref() != Some(a));
        if update.is_empty() && !announcement_changed {
            return None;
        }

        let mut dirty_ids: HashSet<A11yNodeId> = HashSet::new();
        for node in &update.added {
            dirty_ids.insert(node.id);
            if let Some(pid) = node.parent {
                dirty_ids.insert(pid);
            }
        }
        for node in &update.updated {
            dirty_ids.insert(node.id);
            if let Some(pid) = node.parent {
                dirty_ids.insert(pid);
            }
        }
        if !update.removed.is_empty() {
            // Parents of removed nodes must be re-emitted with their pruned `children` lists.
            // `tree` is already post-update, so re-emit any remaining container whose children changed.
            for &rem_id in &update.removed {
                self.terminal_runs.remove(&rem_id);
            }
            for node in tree.iter() {
                if !node.children.is_empty() || node.id == tree.root() {
                    dirty_ids.insert(node.id);
                }
            }
        }

        let active_terminal = select_active_terminal_node(tree);
        let mut ak_nodes = Vec::new();
        let mut sorted_dirty: Vec<A11yNodeId> = dirty_ids.into_iter().collect();
        sorted_dirty.sort();

        for node_id in sorted_dirty {
            let Some(node) = tree.node(node_id) else {
                continue;
            };
            let extra = if node_id == tree.root() {
                &[ACCESSKIT_LIVE_REGION_NODE_ID][..]
            } else {
                &[][..]
            };
            let (t_idx, t_sum) =
                if node.role == A11yRole::Terminal && active_terminal == Some(node_id) {
                    (
                        terminal.and_then(TerminalA11yAdapter::text_index),
                        terminal.and_then(TerminalA11yAdapter::cursor_summary),
                    )
                } else {
                    (None, None)
                };
            let (ak_node, synthetics) = convert_node(node, t_idx, t_sum, extra);
            if !synthetics.is_empty() {
                self.terminal_runs
                    .insert(node_id, synthetics.iter().map(|(id, _)| *id).collect());
            } else if node.role == A11yRole::Terminal {
                self.terminal_runs.remove(&node_id);
            }
            ak_nodes.push((to_accesskit_node_id(node_id), ak_node));
            ak_nodes.extend(synthetics);
        }

        if let Some(ann) = announcement
            && announcement_changed
        {
            self.last_announcement = Some(ann.clone());
            ak_nodes.push((
                ACCESSKIT_LIVE_REGION_NODE_ID,
                build_live_region_node(Some(ann)),
            ));
        }

        let root_id = to_accesskit_node_id(tree.root());
        let focus = tree
            .focus()
            .filter(|id| tree.node(*id).is_some())
            .map_or(root_id, to_accesskit_node_id);

        self.last_revision = tree.revision();

        Some(AkTreeUpdate {
            nodes: ak_nodes,
            tree: None,
            tree_id: AkTreeId::ROOT,
            focus,
        })
    }

    /// Builds a lightweight live-region-only [`accesskit::TreeUpdate`] announcing `announcement`
    /// without rebuilding unaffected chrome or terminal nodes.
    #[must_use]
    pub fn build_announcement_update(
        &mut self,
        tree: &A11yTree,
        announcement: &A11yAnnouncement,
    ) -> AkTreeUpdate {
        if !self.initialized {
            return self.build_initial_tree(tree, None, Some(announcement));
        }
        self.last_announcement = Some(announcement.clone());
        let root_id = to_accesskit_node_id(tree.root());
        let focus = tree
            .focus()
            .filter(|id| tree.node(*id).is_some())
            .map_or(root_id, to_accesskit_node_id);
        AkTreeUpdate {
            nodes: vec![(
                ACCESSKIT_LIVE_REGION_NODE_ID,
                build_live_region_node(Some(announcement)),
            )],
            tree: None,
            tree_id: AkTreeId::ROOT,
            focus,
        }
    }

    /// Translates an incoming [`accesskit::ActionRequest`] into a [`PawshA11yActionRequest`],
    /// queueing it for host consumption and returning the decoded request.
    pub fn handle_action_request(
        &mut self,
        request: &AkActionRequest,
        tree: &A11yTree,
        terminal: Option<&TerminalA11yAdapter>,
    ) -> Option<PawshA11yActionRequest> {
        let target_node = self.resolve_action_target(request.target_node, tree)?;
        let node = tree.node(target_node)?;
        if node.state.disabled {
            return None;
        }

        let mut terminal_selection_cells = None;
        let action = match request.action {
            AkAction::Click => A11yAction::Click,
            AkAction::Focus => A11yAction::Focus,
            AkAction::Blur => A11yAction::Blur,
            AkAction::Expand => A11yAction::Expand,
            AkAction::Collapse => A11yAction::Collapse,
            AkAction::ScrollUp => A11yAction::ScrollUp,
            AkAction::ScrollDown => A11yAction::ScrollDown,
            AkAction::ScrollLeft => A11yAction::ScrollLeft,
            AkAction::ScrollRight => A11yAction::ScrollRight,
            AkAction::ScrollIntoView => A11yAction::ScrollIntoView,
            AkAction::Increment => A11yAction::Increment,
            AkAction::Decrement => A11yAction::Decrement,
            AkAction::ShowContextMenu => A11yAction::ShowContextMenu,
            AkAction::SetValue => {
                let text = match request.data.as_ref() {
                    Some(AkActionData::Value(v)) => v.to_string(),
                    Some(AkActionData::NumericValue(n)) => n.to_string(),
                    _ => return None,
                };
                A11yAction::SetValue(text)
            }
            AkAction::ReplaceSelectedText => {
                let Some(AkActionData::Value(v)) = request.data.as_ref() else {
                    return None;
                };
                A11yAction::ReplaceSelectedText(v.to_string())
            }
            AkAction::SetTextSelection => {
                let Some(AkActionData::SetTextSelection(sel)) = request.data.as_ref() else {
                    return None;
                };
                if node.role == A11yRole::Terminal
                    && let Some(index) = terminal.and_then(TerminalA11yAdapter::text_index)
                {
                    let a_row = decode_terminal_line_row(target_node, sel.anchor.node)?;
                    let f_row = decode_terminal_line_row(target_node, sel.focus.node)?;
                    let a_range = index.line_char_range(a_row)?;
                    let f_range = index.line_char_range(f_row)?;
                    let anchor_offset =
                        (a_range.start + sel.anchor.character_index).min(a_range.end);
                    let focus_offset = (f_range.start + sel.focus.character_index).min(f_range.end);
                    let a_cell = index.char_offset_to_cell(anchor_offset)?;
                    let f_cell = index.char_offset_to_cell(focus_offset)?;
                    terminal_selection_cells = Some((a_cell, f_cell));
                    A11yAction::SetTextSelection {
                        anchor_offset,
                        focus_offset,
                    }
                } else {
                    A11yAction::SetTextSelection {
                        anchor_offset: sel.anchor.character_index,
                        focus_offset: sel.focus.character_index,
                    }
                }
            }
            _ => return None,
        };

        let decoded = PawshA11yActionRequest {
            target_node,
            action,
            terminal_selection_cells,
        };
        if self.pending_actions.len() >= MAX_PENDING_ACTIONS {
            let _ = self.pending_actions.pop_front();
        }
        self.pending_actions.push_back(decoded.clone());
        Some(decoded)
    }

    /// Drains all queued decoded [`PawshA11yActionRequest`]s in FIFO order.
    pub fn drain_action_requests(&mut self) -> Vec<PawshA11yActionRequest> {
        self.pending_actions.drain(..).collect()
    }

    fn resolve_action_target(&self, ak_id: AkNodeId, tree: &A11yTree) -> Option<A11yNodeId> {
        // 1. If an AT targets a synthetic terminal `Role::TextRun` line node, map back to its terminal.
        for (&term_id, runs) in &self.terminal_runs {
            if runs.contains(&ak_id) && tree.node(term_id).is_some() {
                return Some(term_id);
            }
        }
        // 2. Reject the synthetic live-region announcement child (read-only output surface).
        if ak_id == ACCESSKIT_LIVE_REGION_NODE_ID {
            return None;
        }
        // 3. Resolve directly against live `A11yTree` nodes (handles both standard and high-bit IDs).
        let candidate = A11yNodeId::from_raw(ak_id.0)?;
        tree.node(candidate).map(|_| candidate)
    }
}

/// Validates structural AccessKit invariants on a full initial [`accesskit::TreeUpdate`]:
/// root exists, `focus` exists in `nodes`, and every child reference resolves to a node in `nodes`.
pub fn validate_initial_tree_update(update: &AkTreeUpdate) -> Result<(), String> {
    let Some(ref tree) = update.tree else {
        return Err("initial TreeUpdate missing Tree metadata".to_string());
    };
    let present: HashSet<AkNodeId> = update.nodes.iter().map(|(id, _)| *id).collect();
    if !present.contains(&tree.root) {
        return Err(format!("root node {:?} missing from TreeUpdate", tree.root));
    }
    if !present.contains(&update.focus) {
        return Err(format!(
            "focused node {:?} missing from TreeUpdate",
            update.focus
        ));
    }
    for (id, node) in &update.nodes {
        for child_id in node.children() {
            if !present.contains(child_id) {
                return Err(format!("node {id:?} references missing child {child_id:?}"));
            }
        }
        if node.role() == AkRole::TextRun
            && let Some(val) = node.value()
        {
            let sum: usize = node
                .character_lengths()
                .iter()
                .map(|&b| usize::from(b))
                .sum();
            if sum != val.len() {
                return Err(format!(
                    "TextRun {id:?} character_lengths sum ({sum}) != UTF-8 value len ({})",
                    val.len()
                ));
            }
        }
    }
    Ok(())
}

fn select_active_terminal_node(tree: &A11yTree) -> Option<A11yNodeId> {
    if let Some(focus) = tree.focus()
        && tree
            .node(focus)
            .is_some_and(|n| n.role == A11yRole::Terminal)
    {
        return Some(focus);
    }
    tree.preorder_ids()
        .into_iter()
        .find(|&id| tree.node(id).is_some_and(|n| n.role == A11yRole::Terminal))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::a11y::terminal_adapter::TerminalA11yModeState;
    use pawsh_core::{
        CompactCell, CursorState, Locale, RowFlags, SelectionPoint, TerminalRow, TerminalSelection,
        TerminalSize, TerminalSnapshot,
    };
    use std::sync::Arc;

    fn make_snapshot(lines: &[&str]) -> TerminalSnapshot {
        let cols = 40usize;
        let rows = lines.len().max(2);
        let mut snap = TerminalSnapshot::blank(TerminalSize::new(
            u16::try_from(cols).unwrap_or(u16::MAX),
            u16::try_from(rows).unwrap_or(u16::MAX),
        ));
        snap.generation = 7;
        snap.cursor = CursorState {
            row: 0,
            col: 2,
            visible: true,
            ..CursorState::default()
        };
        let mut built = Vec::with_capacity(rows);
        for r in 0..rows {
            let line = lines.get(r).copied().unwrap_or("");
            let mut cells = vec![CompactCell::blank(); cols];
            let mut last_vis = None;
            for (c, ch) in line.chars().enumerate() {
                if c < cols {
                    cells[c].ch = ch;
                    if ch != ' ' {
                        last_vis = Some(u16::try_from(c).unwrap_or(u16::MAX));
                    }
                }
            }
            built.push(Arc::new(TerminalRow {
                generation: 7,
                content_hash: u64::try_from(r + 1).unwrap_or(1),
                cells: cells.into_boxed_slice(),
                extras: None,
                last_visible_col: last_vis,
                row_flags: RowFlags::empty(),
                timestamp_unix_ms: 0,
            }));
        }
        snap.rows = Arc::from(built);
        snap
    }

    #[test]
    fn maps_all_roles_states_bounds_and_terminal_text_runs_with_selection() {
        let mut tree = A11yTree::new(
            A11yNode::new(A11yNodeId::ROOT, A11yRole::Window, "Pawsh")
                .with_bounds(A11yBounds::new(0.0, 0.0, 1280.0, 720.0)),
        );
        let toolbar_id = A11yNodeId(10);
        let btn_id = A11yNodeId(11);
        let chk_id = A11yNodeId(12);
        let term_id = A11yNodeId((1 << 60) | 1);
        let dialog_id = A11yNodeId(100);

        tree.upsert_node(
            A11yNodeId::ROOT,
            A11yNode::new(toolbar_id, A11yRole::Toolbar, "Titlebar")
                .with_bounds(A11yBounds::new(0.0, 0.0, 1280.0, 38.0)),
        )
        .expect("toolbar");
        tree.upsert_node(
            toolbar_id,
            A11yNode::new(btn_id, A11yRole::Button, "New Tab")
                .with_shortcut("Ctrl+Shift+T")
                .with_bounds(A11yBounds::new(12.0, 4.0, 28.0, 28.0)),
        )
        .expect("btn");
        tree.upsert_node(
            toolbar_id,
            A11yNode::new(chk_id, A11yRole::Checkbox, "Broadcast")
                .with_state(A11yState::new().with_checked(true)),
        )
        .expect("chk");
        tree.upsert_node(
            A11yNodeId::ROOT,
            A11yNode::new(dialog_id, A11yRole::Dialog, "Preferences")
                .with_state(A11yState::new().with_modal(true)),
        )
        .expect("dialog");

        let mut adapter = TerminalA11yAdapter::new(Locale::En);
        let mut snap = make_snapshot(&["$ cargo test", "test result: ok"]);
        snap.selection = Some(TerminalSelection {
            start: SelectionPoint { line: 1, col: 0 },
            end: SelectionPoint { line: 1, col: 10 },
            block: false,
        });
        let _ = adapter.sync_snapshot(
            &snap,
            &TerminalA11yModeState {
                session_label: Some("local — zsh".to_string()),
                ..Default::default()
            },
            100,
        );
        let term_node = adapter.build_terminal_node(
            term_id,
            Some("local — zsh"),
            A11yBounds::new(0.0, 38.0, 1280.0, 682.0),
            true,
        );
        tree.upsert_node(A11yNodeId::ROOT, term_node)
            .expect("terminal");
        let _ = tree.set_focus(Some(term_id)).expect("focus");

        let ann = A11yAnnouncement {
            message: "Command succeeded".to_string(),
            politeness: A11yLivePoliteness::Polite,
            timestamp_ms: 200,
        };
        let mut bridge = AccessKitBridge::default();
        let initial = bridge.build_initial_tree(&tree, Some(&adapter), Some(&ann));
        validate_initial_tree_update(&initial).expect("valid initial AccessKit TreeUpdate");

        assert_eq!(initial.focus, to_accesskit_node_id(term_id));
        assert_eq!(
            initial
                .tree
                .as_ref()
                .and_then(|t| t.toolkit_name.as_deref()),
            Some("Pawsh")
        );

        let by_id: HashMap<AkNodeId, &AkNode> =
            initial.nodes.iter().map(|(id, n)| (*id, n)).collect();
        assert_eq!(
            by_id[&to_accesskit_node_id(btn_id)].keyboard_shortcut(),
            Some("Ctrl+Shift+T")
        );
        assert_eq!(
            by_id[&to_accesskit_node_id(chk_id)].toggled(),
            Some(AkToggled::True)
        );
        assert!(by_id[&to_accesskit_node_id(dialog_id)].is_modal());
        assert_eq!(
            by_id[&ACCESSKIT_LIVE_REGION_NODE_ID].live(),
            Some(AkLive::Polite)
        );
        assert_eq!(
            by_id[&ACCESSKIT_LIVE_REGION_NODE_ID].label(),
            Some("Command succeeded")
        );

        let term_ak = by_id[&to_accesskit_node_id(term_id)];
        assert_eq!(term_ak.role(), AkRole::Terminal);
        assert_eq!(term_ak.children().len(), 2);
        let run0 = by_id[&terminal_line_node_id(term_id, 0)];
        assert_eq!(run0.role(), AkRole::TextRun);
        assert_eq!(run0.value(), Some("$ cargo test\n"));
        assert!(term_ak.text_selection().is_some());

        // ActionRequest translation: Click button + SetTextSelection on terminal TextRun
        let click_req = AkActionRequest {
            action: AkAction::Click,
            target_tree: AkTreeId::ROOT,
            target_node: to_accesskit_node_id(btn_id),
            data: None,
        };
        let decoded_click = bridge
            .handle_action_request(&click_req, &tree, Some(&adapter))
            .expect("decoded click");
        assert_eq!(decoded_click.target_node, btn_id);
        assert_eq!(decoded_click.action, A11yAction::Click);

        let sel_req = AkActionRequest {
            action: AkAction::SetTextSelection,
            target_tree: AkTreeId::ROOT,
            target_node: to_accesskit_node_id(term_id),
            data: Some(AkActionData::SetTextSelection(AkTextSelection {
                anchor: AkTextPosition {
                    node: terminal_line_node_id(term_id, 0),
                    character_index: 2,
                },
                focus: AkTextPosition {
                    node: terminal_line_node_id(term_id, 1),
                    character_index: 4,
                },
            })),
        };
        let decoded_sel = bridge
            .handle_action_request(&sel_req, &tree, Some(&adapter))
            .expect("decoded text selection");
        assert_eq!(decoded_sel.target_node, term_id);
        assert_eq!(decoded_sel.terminal_selection_cells, Some(((0, 2), (1, 4))));
        assert_eq!(bridge.drain_action_requests().len(), 2);
    }

    #[test]
    fn incremental_update_emits_only_changed_nodes_and_live_announcements() {
        let mut base = A11yTree::new(A11yNode::new(A11yNodeId::ROOT, A11yRole::Window, "Pawsh"));
        let btn_a = A11yNodeId(2);
        let btn_b = A11yNodeId(3);
        base.upsert_node(
            A11yNodeId::ROOT,
            A11yNode::new(btn_a, A11yRole::Button, "Connect"),
        )
        .expect("btn_a");
        base.upsert_node(
            A11yNodeId::ROOT,
            A11yNode::new(btn_b, A11yRole::Button, "Settings"),
        )
        .expect("btn_b");

        let mut bridge = AccessKitBridge::default();
        let initial = bridge.build_initial_tree(&base, None, None);
        validate_initial_tree_update(&initial).expect("valid initial");

        let mut next = base.clone();
        next.upsert_node(
            A11yNodeId::ROOT,
            A11yNode::new(btn_a, A11yRole::Button, "Reconnect"),
        )
        .expect("rename");
        let _ = next.set_focus(Some(btn_a)).expect("focus");

        let diff = base.diff_to(&next).expect("diff");
        let ann = A11yAnnouncement {
            message: "Connection restored".to_string(),
            politeness: A11yLivePoliteness::Assertive,
            timestamp_ms: 500,
        };
        let inc = bridge
            .build_incremental_update(&next, &diff, None, Some(&ann))
            .expect("incremental update");
        assert!(inc.tree.is_none());
        assert_eq!(inc.focus, to_accesskit_node_id(btn_a));
        assert!(inc.nodes.iter().any(|(id, n)| {
            *id == to_accesskit_node_id(btn_a) && n.label() == Some("Reconnect")
        }));
        assert!(
            !inc.nodes
                .iter()
                .any(|(id, _)| *id == to_accesskit_node_id(btn_b)),
            "unchanged sibling must not be re-emitted"
        );
        assert!(inc.nodes.iter().any(|(id, n)| {
            *id == ACCESSKIT_LIVE_REGION_NODE_ID && n.live() == Some(AkLive::Assertive)
        }));
    }
}
