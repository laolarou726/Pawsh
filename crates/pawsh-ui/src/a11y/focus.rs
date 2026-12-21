//! Deterministic keyboard focus traversal, WAI-ARIA roving `tabindex` control groups,
//! and nested modal focus-trap stack with exact focus restoration on close/`Escape`.

use crate::a11y::tree::{A11yNodeId, A11yRole};
use std::collections::{HashMap, HashSet};
use std::fmt;

/// Identifier for a keyboard focus scope (workspace root, drawer, toolbar, or modal dialog).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FocusScopeId(pub u64);

impl FocusScopeId {
    /// Permanent root workbench focus scope.
    pub const ROOT: Self = Self(1);

    #[inline]
    #[must_use]
    pub const fn new(raw: u64) -> Self {
        Self(raw)
    }
}

impl fmt::Display for FocusScopeId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "scope#{}", self.0)
    }
}

/// Focusable element registered within a [`FocusScopeId`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FocusEntry {
    /// Accessibility node identifier corresponding to this control.
    pub id: A11yNodeId,
    /// Deterministic tab order key (ascending; ties preserve insertion order).
    pub order: i32,
    /// Disabled controls are automatically skipped during Tab and roving arrow traversal.
    pub enabled: bool,
    /// Semantic role controlling whether arrow keys act horizontally (`Tab`/`Toolbar`) or vertically (`List`).
    pub role: A11yRole,
    /// Optional parent roving group (`TabList`, `Toolbar`, or `List` node ID).
    ///
    /// Entries sharing a `group` behave as a WAI-ARIA roving `tabindex` widget: `Tab`/`Shift+Tab`
    /// lands on the group's single active item, while arrow/`Home`/`End` keys move within the group.
    pub group: Option<A11yNodeId>,
}

impl FocusEntry {
    /// Creates an enabled standalone [`FocusEntry`] with `group: None`.
    #[must_use]
    pub const fn new(id: A11yNodeId, order: i32, role: A11yRole) -> Self {
        Self {
            id,
            order,
            enabled: true,
            role,
            group: None,
        }
    }

    #[must_use]
    pub const fn disabled(mut self) -> Self {
        self.enabled = false;
        self
    }

    #[must_use]
    pub const fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// Associates this entry with a roving `TabList`, `Toolbar`, or `List` container.
    #[must_use]
    pub const fn in_group(mut self, group_id: A11yNodeId) -> Self {
        self.group = Some(group_id);
        self
    }
}

/// Linear focus traversal direction (`Tab` vs `Shift+Tab`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FocusDirection {
    Forward,
    Backward,
}

/// Arrow / boundary navigation key for roving `tabindex` controls (`TabList`, `Toolbar`, `List`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RovingKey {
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
}

/// High-level keyboard event routed into [`FocusTrapManager::handle_key`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FocusKeyEvent {
    Tab { shift: bool },
    Roving(RovingKey),
    Escape,
}

/// Result of dispatching a [`FocusKeyEvent`] through [`FocusTrapManager`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FocusMoveOutcome {
    /// Focus moved to the given node.
    Moved(A11yNodeId),
    /// The top-most modal focus trap closed and restored focus to the previous scope.
    ScopePopped {
        popped: FocusScopeId,
        restored: Option<A11yNodeId>,
    },
    /// Keystroke did not change focus (e.g. no enabled focus targets or mismatched roving axis).
    Unchanged,
}

#[derive(Clone, Debug)]
struct FocusScope {
    id: FocusScopeId,
    modal: bool,
    entries: Vec<FocusEntry>,
    active: Option<A11yNodeId>,
    restore_focus: Option<A11yNodeId>,
    roving_active: HashMap<A11yNodeId, A11yNodeId>,
}

impl FocusScope {
    fn new(id: FocusScopeId, modal: bool, entries: Vec<FocusEntry>) -> Self {
        let mut scope = Self {
            id,
            modal,
            entries: Vec::new(),
            active: None,
            restore_focus: None,
            roving_active: HashMap::new(),
        };
        scope.set_entries(entries);
        scope
    }

    fn set_entries(&mut self, mut entries: Vec<FocusEntry>) {
        // Stable sort by `order` preserves insertion order for identical keys.
        entries.sort_by_key(|e| e.order);
        self.entries = entries;

        // Prune stale roving selections pointing to removed or disabled entries.
        self.roving_active.retain(|&group_id, &mut item_id| {
            self.entries
                .iter()
                .any(|e| e.group == Some(group_id) && e.id == item_id && e.enabled)
        });

        // Clear active focus if it no longer exists or became disabled.
        if let Some(cur) = self.active
            && !self.entries.iter().any(|e| e.id == cur && e.enabled)
        {
            self.active = None;
        }
    }

    fn find_entry(&self, id: A11yNodeId) -> Option<&FocusEntry> {
        self.entries.iter().find(|e| e.id == id)
    }

    /// Returns the single active enabled item for a roving group (first enabled member if unset).
    fn active_member_for_group(&self, group_id: A11yNodeId) -> Option<A11yNodeId> {
        if let Some(&remembered) = self.roving_active.get(&group_id)
            && self
                .entries
                .iter()
                .any(|e| e.group == Some(group_id) && e.id == remembered && e.enabled)
        {
            return Some(remembered);
        }
        self.entries
            .iter()
            .find(|e| e.group == Some(group_id) && e.enabled)
            .map(|e| e.id)
    }

    /// Builds the linear `Tab`/`Shift+Tab` stop list: enabled standalone entries plus one
    /// roving representative per `group` in tab order.
    fn tab_stops(&self) -> Vec<A11yNodeId> {
        let mut stops = Vec::new();
        let mut seen_groups = HashSet::new();

        for entry in &self.entries {
            if !entry.enabled {
                continue;
            }
            if let Some(group_id) = entry.group {
                if seen_groups.insert(group_id)
                    && let Some(rep) = self.active_member_for_group(group_id)
                {
                    stops.push(rep);
                }
            } else {
                stops.push(entry.id);
            }
        }
        stops
    }

    fn first_enabled(&self) -> Option<A11yNodeId> {
        self.tab_stops().into_iter().next()
    }

    fn set_active(&mut self, id: A11yNodeId) -> bool {
        let Some(entry) = self.find_entry(id) else {
            return false;
        };
        if !entry.enabled {
            return false;
        }
        if let Some(group_id) = entry.group {
            self.roving_active.insert(group_id, id);
        }
        self.active = Some(id);
        true
    }
}

/// Deterministic keyboard focus traversal and nested modal focus-trap manager.
#[derive(Clone, Debug)]
pub struct FocusTrapManager {
    stack: Vec<FocusScope>,
}

impl Default for FocusTrapManager {
    fn default() -> Self {
        Self::new()
    }
}

impl FocusTrapManager {
    /// Creates a new [`FocusTrapManager`] initialized with an empty non-modal root scope.
    #[must_use]
    pub fn new() -> Self {
        Self {
            stack: vec![FocusScope::new(FocusScopeId::ROOT, false, Vec::new())],
        }
    }

    /// Registers or updates the focusable entries for `scope` (creating a non-modal scope if
    /// `scope` is not yet on the stack).
    pub fn set_scope_entries(&mut self, scope: FocusScopeId, entries: Vec<FocusEntry>) {
        if let Some(existing) = self.stack.iter_mut().find(|s| s.id == scope) {
            existing.set_entries(entries);
        } else {
            self.stack.push(FocusScope::new(scope, false, entries));
        }
    }

    /// Pushes a blocking modal focus-trap scope onto the stack, remembering the exact currently
    /// focused element for restoration when the modal pops, and focusing the first enabled modal entry.
    pub fn push_modal_scope(
        &mut self,
        scope_id: FocusScopeId,
        entries: Vec<FocusEntry>,
    ) -> Option<A11yNodeId> {
        let restore = self.focused();
        // Replace existing scope with same ID if re-pushed idempotently.
        if let Some(pos) = self.stack.iter().position(|s| s.id == scope_id)
            && pos > 0
        {
            let mut existing = self.stack.remove(pos);
            existing.modal = true;
            existing.set_entries(entries);
            existing.restore_focus = restore;
            let first = existing.first_enabled();
            if let Some(id) = first {
                existing.set_active(id);
            }
            self.stack.push(existing);
            return first;
        }

        let mut scope = FocusScope::new(scope_id, true, entries);
        scope.restore_focus = restore;
        let first = scope.first_enabled();
        if let Some(id) = first {
            scope.set_active(id);
        }
        self.stack.push(scope);
        first
    }

    /// Pops the top-most modal focus trap (if active) and restores focus to the exact element
    /// focused before the modal opened (or the first enabled entry in the underlying scope if
    /// the prior element was removed/disabled).
    pub fn pop_modal_scope(&mut self) -> Option<(FocusScopeId, Option<A11yNodeId>)> {
        if self.stack.len() <= 1 || !self.stack.last().is_some_and(|s| s.modal) {
            return None;
        }
        let popped = self.stack.pop()?;
        let restored = self.restore_focus_into_top(popped.restore_focus);
        Some((popped.id, restored))
    }

    /// Pops a specific non-root scope by ID and restores focus if it was on top.
    pub fn pop_scope(&mut self, scope_id: FocusScopeId) -> FocusMoveOutcome {
        if scope_id == FocusScopeId::ROOT {
            return FocusMoveOutcome::Unchanged;
        }
        let Some(pos) = self.stack.iter().position(|s| s.id == scope_id) else {
            return FocusMoveOutcome::Unchanged;
        };
        let was_top = pos + 1 == self.stack.len();
        let popped = self.stack.remove(pos);
        let restored = if was_top {
            self.restore_focus_into_top(popped.restore_focus)
        } else {
            self.focused()
        };
        FocusMoveOutcome::ScopePopped {
            popped: popped.id,
            restored,
        }
    }

    /// Returns the currently active (top-most) [`FocusScopeId`].
    #[inline]
    #[must_use]
    pub fn active_scope(&self) -> FocusScopeId {
        self.stack.last().map_or(FocusScopeId::ROOT, |s| s.id)
    }

    /// Returns `true` when the top-most focus scope is a modal focus trap.
    #[inline]
    #[must_use]
    pub fn is_trapped(&self) -> bool {
        self.stack.last().is_some_and(|s| s.modal)
    }

    /// Returns the number of nested modal focus traps currently active.
    #[inline]
    #[must_use]
    pub fn modal_depth(&self) -> usize {
        self.stack.iter().filter(|s| s.modal).count()
    }

    /// Returns the currently focused [`A11yNodeId`] inside the active scope.
    #[inline]
    #[must_use]
    pub fn focused(&self) -> Option<A11yNodeId> {
        self.stack.last().and_then(|s| s.active)
    }

    /// Focuses `id` if it is enabled inside the active scope (enforcing modal focus traps).
    pub fn set_focus(&mut self, id: A11yNodeId) -> bool {
        self.stack.last_mut().is_some_and(|s| s.set_active(id))
    }

    /// Returns the linear `Tab` stop sequence for the active scope.
    #[must_use]
    pub fn active_tab_stops(&self) -> Vec<A11yNodeId> {
        self.stack
            .last()
            .map_or_else(Vec::new, FocusScope::tab_stops)
    }

    /// Moves focus forward (`Tab`) or backward (`Shift+Tab`) with deterministic wrap-around
    /// within the active scope, skipping disabled entries and respecting roving groups.
    pub fn move_focus(&mut self, dir: FocusDirection) -> Option<A11yNodeId> {
        let scope = self.stack.last_mut()?;
        let stops = scope.tab_stops();
        if stops.is_empty() {
            scope.active = None;
            return None;
        }

        let current_idx = scope.active.and_then(|cur| {
            stops.iter().position(|&id| id == cur).or_else(|| {
                // If active node belongs to a roving group, locate that group's stop.
                let group = scope.find_entry(cur).and_then(|e| e.group)?;
                let rep = scope.active_member_for_group(group)?;
                stops.iter().position(|&id| id == rep)
            })
        });

        let next_idx = match (dir, current_idx) {
            (FocusDirection::Forward, Some(idx)) => (idx + 1) % stops.len(),
            (FocusDirection::Forward, None) => 0,
            (FocusDirection::Backward, Some(idx)) => (idx + stops.len() - 1) % stops.len(),
            (FocusDirection::Backward, None) => stops.len() - 1,
        };

        let next_id = stops[next_idx];
        scope.set_active(next_id);
        Some(next_id)
    }

    /// Handles roving `tabindex` navigation (`Left`/`Right`/`Up`/`Down`/`Home`/`End`) inside
    /// `TabList`, `Toolbar`, and `List` controls with wrap-around and disabled-item skipping.
    pub fn move_roving(&mut self, key: RovingKey) -> Option<A11yNodeId> {
        let scope = self.stack.last_mut()?;
        let current_id = scope.active?;
        let current = scope.find_entry(current_id)?.clone();

        if !roving_key_matches_role(key, current.role) {
            return None;
        }

        let group_members: Vec<A11yNodeId> = if let Some(group_id) = current.group {
            scope
                .entries
                .iter()
                .filter(|e| e.group == Some(group_id) && e.enabled)
                .map(|e| e.id)
                .collect()
        } else if current.role.is_roving_item() {
            // Fallback for ungrouped siblings sharing the same roving role.
            scope
                .entries
                .iter()
                .filter(|e| e.group.is_none() && e.role == current.role && e.enabled)
                .map(|e| e.id)
                .collect()
        } else {
            return None;
        };

        if group_members.is_empty() {
            return None;
        }

        let cur_pos = group_members
            .iter()
            .position(|&id| id == current_id)
            .unwrap_or(0);
        let next_pos = match key {
            RovingKey::Home => 0,
            RovingKey::End => group_members.len() - 1,
            RovingKey::Right | RovingKey::Down => (cur_pos + 1) % group_members.len(),
            RovingKey::Left | RovingKey::Up => {
                (cur_pos + group_members.len() - 1) % group_members.len()
            }
        };

        let next_id = group_members[next_pos];
        scope.set_active(next_id);
        Some(next_id)
    }

    /// Processes a high-level [`FocusKeyEvent`] (`Tab`, `Shift+Tab`, roving arrows, or `Escape`).
    pub fn handle_key(&mut self, event: FocusKeyEvent) -> FocusMoveOutcome {
        match event {
            FocusKeyEvent::Tab { shift } => {
                let dir = if shift {
                    FocusDirection::Backward
                } else {
                    FocusDirection::Forward
                };
                self.move_focus(dir)
                    .map_or(FocusMoveOutcome::Unchanged, FocusMoveOutcome::Moved)
            }
            FocusKeyEvent::Roving(key) => self
                .move_roving(key)
                .map_or(FocusMoveOutcome::Unchanged, FocusMoveOutcome::Moved),
            FocusKeyEvent::Escape => self
                .pop_modal_scope()
                .map_or(FocusMoveOutcome::Unchanged, |(popped, restored)| {
                    FocusMoveOutcome::ScopePopped { popped, restored }
                }),
        }
    }

    fn restore_focus_into_top(&mut self, preferred: Option<A11yNodeId>) -> Option<A11yNodeId> {
        let top = self.stack.last_mut()?;
        if let Some(prev) = preferred
            && top.set_active(prev)
        {
            return Some(prev);
        }
        if let Some(existing) = top.active
            && top.set_active(existing)
        {
            return Some(existing);
        }
        let first = top.first_enabled();
        if let Some(id) = first {
            top.set_active(id);
        }
        first
    }
}

fn roving_key_matches_role(key: RovingKey, role: A11yRole) -> bool {
    match role {
        A11yRole::Tab | A11yRole::Button => matches!(
            key,
            RovingKey::Left | RovingKey::Right | RovingKey::Home | RovingKey::End
        ),
        A11yRole::ListItem => matches!(
            key,
            RovingKey::Up | RovingKey::Down | RovingKey::Home | RovingKey::End
        ),
        A11yRole::TabList | A11yRole::Toolbar | A11yRole::List => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_and_shift_tab_wrap_deterministically_and_skip_disabled_items() {
        let mut fm = FocusTrapManager::new();
        fm.set_scope_entries(
            FocusScopeId::ROOT,
            vec![
                FocusEntry::new(A11yNodeId(30), 30, A11yRole::Terminal),
                FocusEntry::new(A11yNodeId(10), 10, A11yRole::Button),
                FocusEntry::new(A11yNodeId(20), 20, A11yRole::Button).disabled(),
                FocusEntry::new(A11yNodeId(25), 25, A11yRole::TextField),
            ],
        );

        // Order sorted: 10 -> (20 disabled) -> 25 -> 30
        assert_eq!(fm.move_focus(FocusDirection::Forward), Some(A11yNodeId(10)));
        assert_eq!(fm.move_focus(FocusDirection::Forward), Some(A11yNodeId(25)));
        assert_eq!(fm.move_focus(FocusDirection::Forward), Some(A11yNodeId(30)));
        // Wrap around forward
        assert_eq!(fm.move_focus(FocusDirection::Forward), Some(A11yNodeId(10)));
        // Wrap around backward
        assert_eq!(
            fm.move_focus(FocusDirection::Backward),
            Some(A11yNodeId(30))
        );
        assert_eq!(
            fm.move_focus(FocusDirection::Backward),
            Some(A11yNodeId(25))
        );
        // Disabled node cannot be focused programmatically either
        assert!(!fm.set_focus(A11yNodeId(20)));
        assert_eq!(fm.focused(), Some(A11yNodeId(25)));
    }

    #[test]
    fn roving_tabindex_moves_with_arrows_and_exposes_single_tab_stop() {
        let tab_group = A11yNodeId(100);
        let list_group = A11yNodeId(200);
        let mut fm = FocusTrapManager::new();
        fm.set_scope_entries(
            FocusScopeId::ROOT,
            vec![
                FocusEntry::new(A11yNodeId(101), 10, A11yRole::Tab).in_group(tab_group),
                FocusEntry::new(A11yNodeId(102), 11, A11yRole::Tab)
                    .in_group(tab_group)
                    .disabled(),
                FocusEntry::new(A11yNodeId(103), 12, A11yRole::Tab).in_group(tab_group),
                FocusEntry::new(A11yNodeId(104), 13, A11yRole::Tab).in_group(tab_group),
                FocusEntry::new(A11yNodeId(201), 20, A11yRole::ListItem).in_group(list_group),
                FocusEntry::new(A11yNodeId(202), 21, A11yRole::ListItem).in_group(list_group),
                FocusEntry::new(A11yNodeId(300), 30, A11yRole::Terminal),
            ],
        );

        // Tab enters tab_group at first enabled tab (101)
        assert_eq!(
            fm.move_focus(FocusDirection::Forward),
            Some(A11yNodeId(101))
        );
        // Right skips disabled 102 -> lands on 103
        assert_eq!(fm.move_roving(RovingKey::Right), Some(A11yNodeId(103)));
        // End jumps to 104, Right wraps to 101, Left wraps back to 104
        assert_eq!(fm.move_roving(RovingKey::End), Some(A11yNodeId(104)));
        assert_eq!(fm.move_roving(RovingKey::Right), Some(A11yNodeId(101)));
        assert_eq!(fm.move_roving(RovingKey::Left), Some(A11yNodeId(104)));
        // Up/Down ignored on horizontal Tab role
        assert_eq!(fm.move_roving(RovingKey::Down), None);

        // Tab jumps directly from tab_group to list_group (not 103/101!)
        assert_eq!(
            fm.move_focus(FocusDirection::Forward),
            Some(A11yNodeId(201))
        );
        assert_eq!(fm.move_roving(RovingKey::Down), Some(A11yNodeId(202)));
        assert_eq!(fm.move_roving(RovingKey::Down), Some(A11yNodeId(201)));
        assert_eq!(fm.move_roving(RovingKey::Up), Some(A11yNodeId(202)));

        // Tabbing forward then wrapping back lands on remembered active roving tab (104)!
        assert_eq!(
            fm.move_focus(FocusDirection::Forward),
            Some(A11yNodeId(300))
        );
        assert_eq!(
            fm.move_focus(FocusDirection::Forward),
            Some(A11yNodeId(104))
        );
    }

    #[test]
    fn nested_modal_focus_traps_contain_tab_and_restore_exact_focus_on_escape() {
        let mut fm = FocusTrapManager::new();
        let root_btn = A11yNodeId(10);
        let root_term = A11yNodeId(11);
        fm.set_scope_entries(
            FocusScopeId::ROOT,
            vec![
                FocusEntry::new(root_btn, 0, A11yRole::Button),
                FocusEntry::new(root_term, 1, A11yRole::Terminal),
            ],
        );
        assert!(fm.set_focus(root_term));
        assert!(!fm.is_trapped());

        // Open Modal 1 (Settings)
        let modal1 = FocusScopeId::new(2);
        let m1_input = A11yNodeId(20);
        let m1_save = A11yNodeId(21);
        let initial_m1 = fm.push_modal_scope(
            modal1,
            vec![
                FocusEntry::new(m1_input, 0, A11yRole::TextField),
                FocusEntry::new(m1_save, 1, A11yRole::Button),
            ],
        );
        assert_eq!(initial_m1, Some(m1_input));
        assert!(fm.is_trapped());
        assert_eq!(fm.modal_depth(), 1);
        // Background root terminal cannot steal focus while trapped
        assert!(!fm.set_focus(root_term));
        // Tab cycles strictly inside Modal 1
        assert_eq!(fm.move_focus(FocusDirection::Forward), Some(m1_save));
        assert_eq!(fm.move_focus(FocusDirection::Forward), Some(m1_input));
        assert_eq!(fm.move_focus(FocusDirection::Forward), Some(m1_save));

        // Open nested Modal 2 (Danger Confirm) while `m1_save` is focused!
        let modal2 = FocusScopeId::new(3);
        let m2_cancel = A11yNodeId(30);
        let m2_confirm = A11yNodeId(31);
        let initial_m2 = fm.push_modal_scope(
            modal2,
            vec![
                FocusEntry::new(m2_cancel, 0, A11yRole::Button),
                FocusEntry::new(m2_confirm, 1, A11yRole::Button),
            ],
        );
        assert_eq!(initial_m2, Some(m2_cancel));
        assert_eq!(fm.modal_depth(), 2);
        assert_eq!(fm.move_focus(FocusDirection::Forward), Some(m2_confirm));
        assert_eq!(fm.move_focus(FocusDirection::Forward), Some(m2_cancel));

        // Escape pops Modal 2 and restores exact focus to `m1_save` in Modal 1
        assert_eq!(
            fm.handle_key(FocusKeyEvent::Escape),
            FocusMoveOutcome::ScopePopped {
                popped: modal2,
                restored: Some(m1_save),
            }
        );
        assert_eq!(fm.active_scope(), modal1);
        assert_eq!(fm.focused(), Some(m1_save));
        assert_eq!(fm.modal_depth(), 1);

        // Second Escape pops Modal 1 and restores exact focus to `root_term` in ROOT
        assert_eq!(
            fm.handle_key(FocusKeyEvent::Escape),
            FocusMoveOutcome::ScopePopped {
                popped: modal1,
                restored: Some(root_term),
            }
        );
        assert_eq!(fm.active_scope(), FocusScopeId::ROOT);
        assert_eq!(fm.focused(), Some(root_term));
        assert!(!fm.is_trapped());

        // Escape on non-modal ROOT does nothing
        assert_eq!(
            fm.handle_key(FocusKeyEvent::Escape),
            FocusMoveOutcome::Unchanged
        );
    }
}
