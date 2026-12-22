//! Semantic accessibility tree model (`A11yTree`) with parent/child invariant validation
//! and incremental diff updates (`A11yTreeUpdate`).

use crate::a11y::i18n::a11y_text;
use gpui_kit::{Bounds, Pixels};
use pawsh_components::{A11yProps, ComponentA11yRole};
use pawsh_core::Locale;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};

/// Stable non-zero identifier for a node in an [`A11yTree`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct A11yNodeId(pub u64);

impl A11yNodeId {
    /// Reserved root window node identifier (`1`; `0` is never assigned).
    pub const ROOT: Self = Self(1);

    /// Constructs an [`A11yNodeId`] from a raw non-zero `u64` (returns `None` for `0`).
    #[inline]
    #[must_use]
    pub const fn from_raw(raw: u64) -> Option<Self> {
        if raw == 0 { None } else { Some(Self(raw)) }
    }

    /// Returns the underlying `u64` identifier.
    #[inline]
    #[must_use]
    pub const fn raw(self) -> u64 {
        self.0
    }
}

impl fmt::Display for A11yNodeId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "a11y#{}", self.0)
    }
}

/// Thread-safe monotonic allocator for [`A11yNodeId`] values starting above [`A11yNodeId::ROOT`].
#[derive(Debug)]
pub struct A11yIdGenerator {
    next: AtomicU64,
}

impl Default for A11yIdGenerator {
    fn default() -> Self {
        Self::new()
    }
}

impl A11yIdGenerator {
    /// Creates a generator yielding IDs starting from `2` (`A11yNodeId::ROOT` is `1`).
    #[must_use]
    pub const fn new() -> Self {
        Self {
            next: AtomicU64::new(2),
        }
    }

    /// Allocates the next unique [`A11yNodeId`].
    #[inline]
    pub fn next_id(&self) -> A11yNodeId {
        A11yNodeId(self.next.fetch_add(1, Ordering::Relaxed))
    }
}

/// Semantic role of an [`A11yNode`], covering desktop chrome, terminal viewports, and live regions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum A11yRole {
    Window,
    Terminal,
    Document,
    Dialog,
    Navigation,
    Toolbar,
    TabList,
    Tab,
    Button,
    TextField,
    Checkbox,
    List,
    ListItem,
    Status,
    Alert,
    LiveRegion,
    #[default]
    Region,
}

impl A11yRole {
    /// Localized bilingual (`en` / `zh-CN`) human-readable role label.
    #[inline]
    #[must_use]
    pub fn localized_name(self, locale: Locale) -> &'static str {
        let key = match self {
            Self::Window => "role.window",
            Self::Terminal => "role.terminal",
            Self::Document => "role.document",
            Self::Dialog => "role.dialog",
            Self::Navigation => "role.navigation",
            Self::Toolbar => "role.toolbar",
            Self::TabList => "role.tab_list",
            Self::Tab => "role.tab",
            Self::Button => "role.button",
            Self::TextField => "role.text_field",
            Self::Checkbox => "role.checkbox",
            Self::List => "role.list",
            Self::ListItem => "role.list_item",
            Self::Status => "role.status",
            Self::Alert => "role.alert",
            Self::LiveRegion => "role.live_region",
            Self::Region => "role.region",
        };
        a11y_text(locale, key)
    }

    /// Returns `true` when this role is directly interactive via keyboard activation/focus.
    #[inline]
    #[must_use]
    pub const fn is_interactive(self) -> bool {
        matches!(
            self,
            Self::Terminal
                | Self::Tab
                | Self::Button
                | Self::TextField
                | Self::Checkbox
                | Self::ListItem
        )
    }

    /// Returns `true` when this role participates in roving arrow-key navigation.
    #[inline]
    #[must_use]
    pub const fn is_roving_item(self) -> bool {
        matches!(self, Self::Tab | Self::ListItem | Self::Button)
    }

    /// Returns `true` when this role acts as a live-region container.
    #[inline]
    #[must_use]
    pub const fn is_live_container(self) -> bool {
        matches!(self, Self::Status | Self::Alert | Self::LiveRegion)
    }
}

impl From<ComponentA11yRole> for A11yRole {
    fn from(role: ComponentA11yRole) -> Self {
        match role {
            ComponentA11yRole::Button
            | ComponentA11yRole::IconButton
            | ComponentA11yRole::Disclosure => Self::Button,
            ComponentA11yRole::Dialog => Self::Dialog,
            ComponentA11yRole::TextField
            | ComponentA11yRole::SearchField
            | ComponentA11yRole::PasswordField => Self::TextField,
            ComponentA11yRole::TabList => Self::TabList,
            ComponentA11yRole::Tab => Self::Tab,
            ComponentA11yRole::Toolbar => Self::Toolbar,
            ComponentA11yRole::Navigation => Self::Navigation,
            ComponentA11yRole::List => Self::List,
            ComponentA11yRole::ListItem => Self::ListItem,
            ComponentA11yRole::Checkbox | ComponentA11yRole::Switch => Self::Checkbox,
            ComponentA11yRole::Region => Self::Region,
            ComponentA11yRole::Alert => Self::Alert,
            ComponentA11yRole::Status => Self::Status,
        }
    }
}

/// Screen-reader interruption priority for live region updates and announcements.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum A11yLivePoliteness {
    /// Do not announce automatically.
    #[default]
    Off,
    /// Speak at the next natural pause without interrupting ongoing speech.
    Polite,
    /// Interrupt current speech immediately (errors, alerts, confirmations).
    Assertive,
}

/// Window-space bounding rectangle in logical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct A11yBounds {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl A11yBounds {
    /// Creates a new [`A11yBounds`] rectangle.
    #[inline]
    #[must_use]
    pub const fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    /// Converts GPUI layout [`Bounds<Pixels>`] into [`A11yBounds`].
    #[inline]
    #[must_use]
    pub fn from_gpui(bounds: Bounds<Pixels>) -> Self {
        Self {
            x: f32::from(bounds.origin.x),
            y: f32::from(bounds.origin.y),
            width: f32::from(bounds.size.width),
            height: f32::from(bounds.size.height),
        }
    }

    /// Returns `true` when width or height is non-positive.
    #[inline]
    #[must_use]
    pub fn is_empty(self) -> bool {
        self.width <= 0.0 || self.height <= 0.0
    }

    /// Returns `true` when logical point `(px, py)` falls inside this rectangle.
    #[inline]
    #[must_use]
    pub fn contains(self, px: f32, py: f32) -> bool {
        !self.is_empty()
            && px >= self.x
            && px <= self.x + self.width
            && py >= self.y
            && py <= self.y + self.height
    }
}

/// Accessibility state flags attached to an [`A11yNode`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct A11yState {
    pub focused: bool,
    pub selected: bool,
    pub expanded: Option<bool>,
    pub disabled: bool,
    pub modal: bool,
    pub checked: Option<bool>,
    pub busy: bool,
}

impl A11yState {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            focused: false,
            selected: false,
            expanded: None,
            disabled: false,
            modal: false,
            checked: None,
            busy: false,
        }
    }

    #[must_use]
    pub const fn with_focused(mut self, focused: bool) -> Self {
        self.focused = focused;
        self
    }

    #[must_use]
    pub const fn with_selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    #[must_use]
    pub const fn with_expanded(mut self, expanded: bool) -> Self {
        self.expanded = Some(expanded);
        self
    }

    #[must_use]
    pub const fn with_disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    #[must_use]
    pub const fn with_modal(mut self, modal: bool) -> Self {
        self.modal = modal;
        self
    }

    #[must_use]
    pub const fn with_checked(mut self, checked: bool) -> Self {
        self.checked = Some(checked);
        self
    }

    #[must_use]
    pub const fn with_busy(mut self, busy: bool) -> Self {
        self.busy = busy;
        self
    }

    #[inline]
    #[must_use]
    pub const fn is_expanded(self) -> bool {
        matches!(self.expanded, Some(true))
    }

    #[inline]
    #[must_use]
    pub const fn is_checked(self) -> bool {
        matches!(self.checked, Some(true))
    }
}

/// Single semantic node inside an [`A11yTree`].
#[derive(Clone, Debug, PartialEq)]
pub struct A11yNode {
    pub id: A11yNodeId,
    pub role: A11yRole,
    pub label: String,
    pub description: Option<String>,
    pub value: Option<String>,
    pub bounds: A11yBounds,
    pub state: A11yState,
    pub live: A11yLivePoliteness,
    pub parent: Option<A11yNodeId>,
    pub children: Vec<A11yNodeId>,
    pub shortcut: Option<String>,
}

impl A11yNode {
    /// Creates a new [`A11yNode`] with empty bounds, default state, and no children.
    #[must_use]
    pub fn new(id: A11yNodeId, role: A11yRole, label: impl Into<String>) -> Self {
        Self {
            id,
            role,
            label: label.into(),
            description: None,
            value: None,
            bounds: A11yBounds::default(),
            state: A11yState::default(),
            live: match role {
                A11yRole::Alert => A11yLivePoliteness::Assertive,
                A11yRole::Status | A11yRole::LiveRegion => A11yLivePoliteness::Polite,
                _ => A11yLivePoliteness::Off,
            },
            parent: None,
            children: Vec::new(),
            shortcut: None,
        }
    }

    /// Builds an [`A11yNode`] directly from [`pawsh_components::A11yProps`].
    #[must_use]
    pub fn from_component_props(
        id: A11yNodeId,
        props: &A11yProps,
        fallback_label: &str,
        bounds: A11yBounds,
    ) -> Self {
        let role = props.role.map_or(A11yRole::Region, A11yRole::from);
        let mut node = Self::new(id, role, props.effective_label(fallback_label));
        node.description = props.description.as_ref().map(ToString::to_string);
        node.shortcut = props.shortcut.as_ref().map(ToString::to_string);
        node.bounds = bounds;
        node.state = A11yState {
            focused: props.focus_ring,
            selected: props.selected.unwrap_or(false),
            expanded: props.expanded,
            disabled: props.disabled,
            modal: props.modal,
            checked: props.checked,
            busy: false,
        };
        node
    }

    #[must_use]
    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    #[must_use]
    pub fn with_value(mut self, value: impl Into<String>) -> Self {
        self.value = Some(value.into());
        self
    }

    #[must_use]
    pub const fn with_bounds(mut self, bounds: A11yBounds) -> Self {
        self.bounds = bounds;
        self
    }

    #[must_use]
    pub const fn with_state(mut self, state: A11yState) -> Self {
        self.state = state;
        self
    }

    #[must_use]
    pub const fn with_live(mut self, live: A11yLivePoliteness) -> Self {
        self.live = live;
        self
    }

    #[must_use]
    pub fn with_shortcut(mut self, shortcut: impl Into<String>) -> Self {
        self.shortcut = Some(shortcut.into());
        self
    }
}

/// Validation and mutation errors raised by [`A11yTree`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum A11yTreeError {
    MissingRoot {
        root: A11yNodeId,
    },
    InvalidNodeId {
        node: A11yNodeId,
    },
    InvalidParent {
        node: A11yNodeId,
        parent: A11yNodeId,
    },
    SelfParent {
        node: A11yNodeId,
    },
    CycleDetected {
        node: A11yNodeId,
        ancestor: A11yNodeId,
    },
    DuplicateChild {
        parent: A11yNodeId,
        child: A11yNodeId,
    },
    OrphanedNode {
        node: A11yNodeId,
    },
    RootCannotHaveParent {
        root: A11yNodeId,
    },
    CannotRemoveRoot {
        root: A11yNodeId,
    },
    NodeNotFound {
        node: A11yNodeId,
    },
    ChildParentMismatch {
        parent: A11yNodeId,
        child: A11yNodeId,
    },
}

impl fmt::Display for A11yTreeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingRoot { root } => write!(f, "missing root node {root}"),
            Self::InvalidNodeId { node } => write!(f, "invalid node id {node}"),
            Self::InvalidParent { node, parent } => {
                write!(f, "node {node} references missing parent {parent}")
            }
            Self::SelfParent { node } => write!(f, "node {node} cannot be its own parent"),
            Self::CycleDetected { node, ancestor } => {
                write!(
                    f,
                    "cycle detected assigning {node} under descendant {ancestor}"
                )
            }
            Self::DuplicateChild { parent, child } => {
                write!(f, "parent {parent} contains duplicate child {child}")
            }
            Self::OrphanedNode { node } => {
                write!(f, "node {node} is unreachable from root")
            }
            Self::RootCannotHaveParent { root } => {
                write!(f, "root node {root} must not have a parent")
            }
            Self::CannotRemoveRoot { root } => write!(f, "cannot remove root node {root}"),
            Self::NodeNotFound { node } => write!(f, "node {node} not found"),
            Self::ChildParentMismatch { parent, child } => {
                write!(
                    f,
                    "child {child} listed under parent {parent} has mismatched parent link"
                )
            }
        }
    }
}

impl std::error::Error for A11yTreeError {}

/// Incremental delta between two revisions of an [`A11yTree`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct A11yTreeUpdate {
    pub revision: u64,
    pub root: Option<A11yNodeId>,
    pub focus: Option<A11yNodeId>,
    pub focus_changed: bool,
    pub added: Vec<A11yNode>,
    pub updated: Vec<A11yNode>,
    pub removed: Vec<A11yNodeId>,
}

impl A11yTreeUpdate {
    /// Returns `true` when no nodes were added, updated, or removed and focus did not change.
    #[inline]
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.added.is_empty()
            && self.updated.is_empty()
            && self.removed.is_empty()
            && !self.focus_changed
    }
}

/// Validated semantic accessibility tree with O(1) node lookups and incremental diff generation.
#[derive(Clone, Debug, PartialEq)]
pub struct A11yTree {
    root: A11yNodeId,
    focus: Option<A11yNodeId>,
    revision: u64,
    nodes: HashMap<A11yNodeId, A11yNode>,
}

impl A11yTree {
    /// Creates a new [`A11yTree`] rooted at `root_node` (forcing `root_node.parent = None`).
    #[must_use]
    pub fn new(mut root_node: A11yNode) -> Self {
        let root = if root_node.id.raw() == 0 {
            A11yNodeId::ROOT
        } else {
            root_node.id
        };
        root_node.id = root;
        root_node.parent = None;
        root_node.children.clear();
        let mut nodes = HashMap::new();
        nodes.insert(root, root_node);
        Self {
            root,
            focus: None,
            revision: 1,
            nodes,
        }
    }

    /// Root window node identifier.
    #[inline]
    #[must_use]
    pub const fn root(&self) -> A11yNodeId {
        self.root
    }

    /// Monotonic revision counter bumped on every committed mutation.
    #[inline]
    #[must_use]
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    /// Currently focused node identifier, if any.
    #[inline]
    #[must_use]
    pub const fn focus(&self) -> Option<A11yNodeId> {
        self.focus
    }

    /// Total number of nodes in the tree (always `>= 1` including root).
    #[inline]
    #[must_use]
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// Returns `true` if the tree has no nodes.
    #[inline]
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Looks up a node by ID.
    #[inline]
    #[must_use]
    pub fn node(&self, id: A11yNodeId) -> Option<&A11yNode> {
        self.nodes.get(&id)
    }

    /// Returns an iterator over all nodes in the tree.
    pub fn iter(&self) -> impl Iterator<Item = &A11yNode> {
        self.nodes.values()
    }

    /// Updates root node metadata (preserving existing children).
    pub fn update_root(&mut self, mut root_node: A11yNode) -> Result<(), A11yTreeError> {
        if root_node.id != self.root {
            return Err(A11yTreeError::InvalidNodeId { node: root_node.id });
        }
        let existing_children = self
            .nodes
            .get(&self.root)
            .ok_or(A11yTreeError::MissingRoot { root: self.root })?
            .children
            .clone();
        root_node.parent = None;
        root_node.children = existing_children;
        root_node.state.focused = self.focus == Some(self.root);
        self.nodes.insert(self.root, root_node);
        self.revision = self.revision.saturating_add(1);
        Ok(())
    }

    /// Inserts or updates `node` beneath `parent`, validating parent existence, non-root
    /// placement, and cycle safety. Preserves existing children when updating an existing node.
    pub fn upsert_node(
        &mut self,
        parent: A11yNodeId,
        mut node: A11yNode,
    ) -> Result<(), A11yTreeError> {
        if node.id.raw() == 0 {
            return Err(A11yTreeError::InvalidNodeId { node: node.id });
        }
        if node.id == self.root {
            return Err(A11yTreeError::RootCannotHaveParent { root: self.root });
        }
        if node.id == parent {
            return Err(A11yTreeError::SelfParent { node: node.id });
        }
        if !self.nodes.contains_key(&parent) {
            return Err(A11yTreeError::InvalidParent {
                node: node.id,
                parent,
            });
        }

        // Cycle check when reparenting an existing node: `parent` must not lie in `node`'s subtree.
        if self.nodes.contains_key(&node.id) && self.is_ancestor(node.id, parent) {
            return Err(A11yTreeError::CycleDetected {
                node: node.id,
                ancestor: parent,
            });
        }

        let (old_parent, existing_children) = self
            .nodes
            .get(&node.id)
            .map_or((None, Vec::new()), |existing| {
                (existing.parent, existing.children.clone())
            });

        // Detach from old parent if reparenting.
        if let Some(prev_parent) = old_parent
            && prev_parent != parent
            && let Some(prev) = self.nodes.get_mut(&prev_parent)
        {
            prev.children.retain(|&child| child != node.id);
        }

        // Attach to new parent without creating duplicates.
        if let Some(parent_node) = self.nodes.get_mut(&parent)
            && !parent_node.children.contains(&node.id)
        {
            parent_node.children.push(node.id);
        }

        node.parent = Some(parent);
        node.children = existing_children;
        node.state.focused = self.focus == Some(node.id);
        self.nodes.insert(node.id, node);
        self.revision = self.revision.saturating_add(1);
        Ok(())
    }

    /// Removes `id` and all of its descendants from the tree, returning removed node IDs.
    pub fn remove_subtree(&mut self, id: A11yNodeId) -> Result<Vec<A11yNodeId>, A11yTreeError> {
        if id == self.root {
            return Err(A11yTreeError::CannotRemoveRoot { root: self.root });
        }
        let parent_id = self
            .nodes
            .get(&id)
            .ok_or(A11yTreeError::NodeNotFound { node: id })?
            .parent;

        if let Some(pid) = parent_id
            && let Some(parent) = self.nodes.get_mut(&pid)
        {
            parent.children.retain(|&c| c != id);
        }

        let mut removed = Vec::new();
        let mut stack = vec![id];
        while let Some(cur) = stack.pop() {
            if let Some(node) = self.nodes.remove(&cur) {
                removed.push(cur);
                if self.focus == Some(cur) {
                    self.focus = None;
                }
                stack.extend(node.children);
            }
        }
        self.revision = self.revision.saturating_add(1);
        Ok(removed)
    }

    /// Moves focus to `id` (or clears focus when `None`), returning `true` if focus changed.
    pub fn set_focus(&mut self, id: Option<A11yNodeId>) -> Result<bool, A11yTreeError> {
        if let Some(target) = id
            && !self.nodes.contains_key(&target)
        {
            return Err(A11yTreeError::NodeNotFound { node: target });
        }
        if self.focus == id {
            return Ok(false);
        }
        if let Some(prev) = self.focus
            && let Some(prev_node) = self.nodes.get_mut(&prev)
        {
            prev_node.state.focused = false;
        }
        if let Some(next) = id
            && let Some(next_node) = self.nodes.get_mut(&next)
        {
            next_node.state.focused = true;
        }
        self.focus = id;
        self.revision = self.revision.saturating_add(1);
        Ok(true)
    }

    /// Validates all structural invariants: root exists without parent, every child link matches
    /// its parent link without duplicates, and every node is reachable from root (no orphans or cycles).
    pub fn validate(&self) -> Result<(), A11yTreeError> {
        let root_node = self
            .nodes
            .get(&self.root)
            .ok_or(A11yTreeError::MissingRoot { root: self.root })?;
        if root_node.parent.is_some() {
            return Err(A11yTreeError::RootCannotHaveParent { root: self.root });
        }
        if let Some(focused) = self.focus
            && !self.nodes.contains_key(&focused)
        {
            return Err(A11yTreeError::NodeNotFound { node: focused });
        }

        for (&id, node) in &self.nodes {
            if id.raw() == 0 || node.id != id {
                return Err(A11yTreeError::InvalidNodeId { node: id });
            }
            if id != self.root {
                let Some(parent_id) = node.parent else {
                    return Err(A11yTreeError::OrphanedNode { node: id });
                };
                if parent_id == id {
                    return Err(A11yTreeError::SelfParent { node: id });
                }
                let Some(parent_node) = self.nodes.get(&parent_id) else {
                    return Err(A11yTreeError::InvalidParent {
                        node: id,
                        parent: parent_id,
                    });
                };
                if !parent_node.children.contains(&id) {
                    return Err(A11yTreeError::ChildParentMismatch {
                        parent: parent_id,
                        child: id,
                    });
                }
            }

            let mut seen_children = HashSet::with_capacity(node.children.len());
            for &child_id in &node.children {
                if !seen_children.insert(child_id) {
                    return Err(A11yTreeError::DuplicateChild {
                        parent: id,
                        child: child_id,
                    });
                }
                let Some(child) = self.nodes.get(&child_id) else {
                    return Err(A11yTreeError::NodeNotFound { node: child_id });
                };
                if child.parent != Some(id) {
                    return Err(A11yTreeError::ChildParentMismatch {
                        parent: id,
                        child: child_id,
                    });
                }
            }
        }

        // Reachability & cycle verification from root via DFS.
        let mut visited = HashSet::with_capacity(self.nodes.len());
        let mut stack = vec![self.root];
        while let Some(cur) = stack.pop() {
            if !visited.insert(cur) {
                return Err(A11yTreeError::CycleDetected {
                    node: cur,
                    ancestor: self.root,
                });
            }
            if let Some(node) = self.nodes.get(&cur) {
                stack.extend(node.children.iter().copied());
            }
        }

        if visited.len() != self.nodes.len() {
            for &id in self.nodes.keys() {
                if !visited.contains(&id) {
                    return Err(A11yTreeError::OrphanedNode { node: id });
                }
            }
        }

        Ok(())
    }

    /// Computes a deterministic minimal incremental [`A11yTreeUpdate`] transforming `self` into `next`.
    pub fn diff_to(&self, next: &Self) -> Result<A11yTreeUpdate, A11yTreeError> {
        next.validate()?;

        let mut added = Vec::new();
        let mut updated = Vec::new();
        let mut removed = Vec::new();

        for (&id, next_node) in &next.nodes {
            match self.nodes.get(&id) {
                None => added.push(next_node.clone()),
                Some(prev_node) if prev_node != next_node => updated.push(next_node.clone()),
                Some(_) => {}
            }
        }
        for &id in self.nodes.keys() {
            if !next.nodes.contains_key(&id) {
                removed.push(id);
            }
        }

        added.sort_by_key(|n| n.id);
        updated.sort_by_key(|n| n.id);
        removed.sort();

        Ok(A11yTreeUpdate {
            revision: self.revision.max(next.revision).saturating_add(1),
            root: Some(next.root),
            focus: next.focus,
            focus_changed: self.focus != next.focus,
            added,
            updated,
            removed,
        })
    }

    /// Applies an incremental [`A11yTreeUpdate`] atomically (rolling back if validation fails).
    pub fn apply_update(&mut self, update: &A11yTreeUpdate) -> Result<(), A11yTreeError> {
        let mut candidate = self.clone();

        if let Some(root) = update.root {
            candidate.root = root;
        }
        for &id in &update.removed {
            if id == candidate.root {
                return Err(A11yTreeError::CannotRemoveRoot { root: id });
            }
            candidate.nodes.remove(&id);
        }
        for node in &update.added {
            candidate.nodes.insert(node.id, node.clone());
        }
        for node in &update.updated {
            candidate.nodes.insert(node.id, node.clone());
        }
        if update.focus_changed || update.focus != candidate.focus {
            if let Some(prev) = candidate.focus
                && let Some(prev_node) = candidate.nodes.get_mut(&prev)
            {
                prev_node.state.focused = false;
            }
            candidate.focus = update.focus;
            if let Some(next) = candidate.focus
                && let Some(next_node) = candidate.nodes.get_mut(&next)
            {
                next_node.state.focused = true;
            }
        }
        candidate.revision = update.revision.max(self.revision.saturating_add(1));
        candidate.validate()?;
        *self = candidate;
        Ok(())
    }

    /// Returns node IDs in deterministic pre-order traversal starting at root.
    #[must_use]
    pub fn preorder_ids(&self) -> Vec<A11yNodeId> {
        let mut out = Vec::with_capacity(self.nodes.len());
        let mut stack = vec![self.root];
        while let Some(id) = stack.pop() {
            if let Some(node) = self.nodes.get(&id) {
                out.push(id);
                for &child in node.children.iter().rev() {
                    stack.push(child);
                }
            }
        }
        out
    }

    /// Hit-tests logical coordinates `(x, y)` returning the deepest descendant node containing the point.
    #[must_use]
    pub fn hit_test(&self, x: f32, y: f32) -> Option<A11yNodeId> {
        fn walk(tree: &A11yTree, id: A11yNodeId, x: f32, y: f32) -> Option<A11yNodeId> {
            let node = tree.nodes.get(&id)?;
            // Search children in reverse paint order (top-most overlay wins).
            for &child_id in node.children.iter().rev() {
                if let Some(hit) = walk(tree, child_id, x, y) {
                    return Some(hit);
                }
            }
            node.bounds.contains(x, y).then_some(id)
        }
        walk(self, self.root, x, y)
    }

    fn is_ancestor(&self, possible_ancestor: A11yNodeId, mut current: A11yNodeId) -> bool {
        let mut guard = self.nodes.len();
        while guard > 0 {
            if current == possible_ancestor {
                return true;
            }
            let Some(parent) = self.nodes.get(&current).and_then(|n| n.parent) else {
                return false;
            };
            current = parent;
            guard -= 1;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tree_construction_validation_and_incremental_diff_apply() {
        let mut base = A11yTree::new(
            A11yNode::new(A11yNodeId::ROOT, A11yRole::Window, "Pawsh")
                .with_bounds(A11yBounds::new(0.0, 0.0, 1280.0, 720.0)),
        );
        let toolbar_id = A11yNodeId(2);
        let btn_id = A11yNodeId(3);
        let term_id = A11yNodeId(4);

        base.upsert_node(
            A11yNodeId::ROOT,
            A11yNode::new(toolbar_id, A11yRole::Toolbar, "Titlebar")
                .with_bounds(A11yBounds::new(0.0, 0.0, 1280.0, 38.0)),
        )
        .unwrap();
        base.upsert_node(
            toolbar_id,
            A11yNode::new(btn_id, A11yRole::Button, "New Tab")
                .with_bounds(A11yBounds::new(10.0, 4.0, 30.0, 30.0)),
        )
        .unwrap();
        base.upsert_node(
            A11yNodeId::ROOT,
            A11yNode::new(term_id, A11yRole::Terminal, "Terminal")
                .with_bounds(A11yBounds::new(0.0, 38.0, 1280.0, 682.0)),
        )
        .unwrap();
        base.set_focus(Some(term_id)).unwrap();
        base.validate().unwrap();

        assert_eq!(base.hit_test(15.0, 10.0), Some(btn_id));
        assert_eq!(base.hit_test(500.0, 300.0), Some(term_id));

        // Clone and mutate `next`: rename button, add status bar, move focus.
        let mut next = base.clone();
        let status_id = A11yNodeId(5);
        next.upsert_node(
            toolbar_id,
            A11yNode::new(btn_id, A11yRole::Button, "New Local Tab")
                .with_bounds(A11yBounds::new(10.0, 4.0, 30.0, 30.0)),
        )
        .unwrap();
        next.upsert_node(
            A11yNodeId::ROOT,
            A11yNode::new(status_id, A11yRole::Status, "Connected"),
        )
        .unwrap();
        next.set_focus(Some(btn_id)).unwrap();

        let update = base.diff_to(&next).unwrap();
        assert!(!update.is_empty());
        assert!(update.focus_changed);
        assert_eq!(update.focus, Some(btn_id));
        assert_eq!(update.added.len(), 1);
        assert_eq!(update.added[0].id, status_id);
        assert!(update.updated.iter().any(|n| n.id == btn_id));
        assert_eq!(update.removed, Vec::<A11yNodeId>::new());

        base.apply_update(&update).unwrap();
        assert_eq!(base.node(btn_id).unwrap().label, "New Local Tab");
        assert_eq!(base.focus(), Some(btn_id));
        assert!(base.node(btn_id).unwrap().state.focused);
        assert!(!base.node(term_id).unwrap().state.focused);
        assert!(base.node(status_id).is_some());
        base.validate().unwrap();
    }

    #[test]
    fn tree_rejects_invalid_parent_self_parent_cycles_and_root_removal() {
        let mut tree = A11yTree::new(A11yNode::new(A11yNodeId::ROOT, A11yRole::Window, "Pawsh"));

        // Missing parent rejected
        let err = tree
            .upsert_node(
                A11yNodeId(999),
                A11yNode::new(A11yNodeId(2), A11yRole::Button, "Orphan"),
            )
            .unwrap_err();
        assert_eq!(
            err,
            A11yTreeError::InvalidParent {
                node: A11yNodeId(2),
                parent: A11yNodeId(999),
            }
        );

        // Self parent rejected
        assert_eq!(
            tree.upsert_node(
                A11yNodeId(2),
                A11yNode::new(A11yNodeId(2), A11yRole::Region, "Self"),
            )
            .unwrap_err(),
            A11yTreeError::SelfParent {
                node: A11yNodeId(2),
            }
        );

        // Build chain ROOT -> 2 -> 3 and attempt cycle 2 under 3
        tree.upsert_node(
            A11yNodeId::ROOT,
            A11yNode::new(A11yNodeId(2), A11yRole::Region, "Outer"),
        )
        .unwrap();
        tree.upsert_node(
            A11yNodeId(2),
            A11yNode::new(A11yNodeId(3), A11yRole::Region, "Inner"),
        )
        .unwrap();
        assert_eq!(
            tree.upsert_node(
                A11yNodeId(3),
                A11yNode::new(A11yNodeId(2), A11yRole::Region, "Cycle"),
            )
            .unwrap_err(),
            A11yTreeError::CycleDetected {
                node: A11yNodeId(2),
                ancestor: A11yNodeId(3),
            }
        );

        // Root cannot be removed
        assert_eq!(
            tree.remove_subtree(A11yNodeId::ROOT).unwrap_err(),
            A11yTreeError::CannotRemoveRoot {
                root: A11yNodeId::ROOT,
            }
        );

        // Invalid incremental update rolls back without mutating tree
        let bad_update = A11yTreeUpdate {
            revision: 99,
            root: Some(A11yNodeId::ROOT),
            focus: None,
            focus_changed: false,
            added: vec![A11yNode {
                id: A11yNodeId(50),
                role: A11yRole::Button,
                label: "Dangling".to_string(),
                description: None,
                value: None,
                bounds: A11yBounds::default(),
                state: A11yState::default(),
                live: A11yLivePoliteness::Off,
                parent: Some(A11yNodeId(777)),
                children: Vec::new(),
                shortcut: None,
            }],
            updated: Vec::new(),
            removed: Vec::new(),
        };
        assert!(tree.apply_update(&bad_update).is_err());
        assert!(tree.node(A11yNodeId(50)).is_none());
        tree.validate().unwrap();
    }
}
