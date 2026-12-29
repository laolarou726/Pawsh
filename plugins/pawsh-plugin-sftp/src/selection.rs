//! Multi-selection, Windows File Explorer interaction semantics, marquee rubber-band geometry,
//! and parent-directory (`..`) exclusion guards for `pawsh.sftp`.

use std::collections::HashSet;
use std::hash::Hash;
use std::path::Path;

/// Identifies which file-browser pane currently owns selection/keyboard focus in dual-pane views.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SftpPaneFocus {
    Local,
    #[default]
    Remote,
}

/// Modifier flags governing click-based multi-selection semantics.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SelectionModifiers {
    /// Ctrl on Windows/Linux or Cmd (`platform`) on macOS.
    pub toggle: bool,
    /// Shift key for contiguous range selection from the selection anchor.
    pub range: bool,
}

impl SelectionModifiers {
    pub const PLAIN: Self = Self {
        toggle: false,
        range: false,
    };
    pub const TOGGLE: Self = Self {
        toggle: true,
        range: false,
    };
    pub const RANGE: Self = Self {
        toggle: false,
        range: true,
    };
    pub const TOGGLE_RANGE: Self = Self {
        toggle: true,
        range: true,
    };

    #[inline]
    pub const fn from_gpui(mods: gpui_kit::Modifiers) -> Self {
        Self {
            toggle: mods.control || mods.platform,
            range: mods.shift,
        }
    }
}

/// Combination mode applied when updating selection from a marquee drag rectangle.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MarqueeSelectionMode {
    /// Normal drag: replaces the selection with all selectable items intersecting the box.
    #[default]
    Replace,
    /// Ctrl/Cmd + drag: XOR-toggles items intersecting the box against the pre-drag selection.
    Toggle,
    /// Shift + drag: adds items intersecting the box to the pre-drag selection.
    Add,
}

impl MarqueeSelectionMode {
    #[inline]
    pub const fn from_modifiers(mods: SelectionModifiers) -> Self {
        if mods.toggle {
            Self::Toggle
        } else if mods.range {
            Self::Add
        } else {
            Self::Replace
        }
    }
}

/// Axis-aligned rectangle in list content-space logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ContentRect {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl ContentRect {
    /// Constructs a normalized rectangle from two drag endpoints in any direction.
    #[inline]
    #[must_use]
    pub fn from_points(x0: f32, y0: f32, x1: f32, y1: f32) -> Self {
        Self {
            left: x0.min(x1),
            top: y0.min(y1),
            right: x0.max(x1),
            bottom: y0.max(y1),
        }
    }

    #[inline]
    #[must_use]
    pub fn width(&self) -> f32 {
        (self.right - self.left).max(0.0)
    }

    #[inline]
    #[must_use]
    pub fn height(&self) -> f32 {
        (self.bottom - self.top).max(0.0)
    }

    /// Returns `true` when `self` and `other` intersect (inclusive edges).
    #[inline]
    #[must_use]
    pub fn intersects(&self, other: &Self) -> bool {
        self.left <= other.right
            && self.right >= other.left
            && self.top <= other.bottom
            && self.bottom >= other.top
    }
}

/// Uniform-row virtualized file list geometry in content-space logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UniformListLayout {
    pub pad_left: f32,
    pub pad_right: f32,
    pub pad_top: f32,
    pub list_width: f32,
    pub row_height: f32,
    pub row_gap: f32,
    pub row_count: usize,
}

impl UniformListLayout {
    /// Returns the content-space bounding rectangle of row `index`, if in range.
    #[must_use]
    pub fn row_bounds(&self, index: usize) -> Option<ContentRect> {
        if index >= self.row_count || !self.row_height.is_finite() || self.row_height <= 0.0 {
            return None;
        }
        let stride = self.row_height + self.row_gap.max(0.0);
        let top = self.pad_top + (index as f32) * stride;
        let bottom = top + self.row_height;
        let left = self.pad_left;
        let right = (self.list_width - self.pad_right).max(left);
        Some(ContentRect {
            left,
            top,
            right,
            bottom,
        })
    }

    /// Returns the bottom Y coordinate of the last row in content-space, or `pad_top` when empty.
    #[must_use]
    pub fn content_bottom(&self) -> f32 {
        if self.row_count == 0 || !self.row_height.is_finite() || self.row_height <= 0.0 {
            return self.pad_top;
        }
        let stride = self.row_height + self.row_gap.max(0.0);
        self.pad_top + ((self.row_count - 1) as f32) * stride + self.row_height
    }

    /// Computes all row indices `0..row_count` whose bounds intersect `marquee`.
    /// Runs in `O(1 + K)` time (where `K` is the number of intersecting rows).
    #[must_use]
    pub fn intersecting_rows(&self, marquee: &ContentRect) -> Vec<usize> {
        if self.row_count == 0 || !self.row_height.is_finite() || self.row_height <= 0.0 {
            return Vec::new();
        }
        let row_left = self.pad_left;
        let row_right = (self.list_width - self.pad_right).max(row_left);
        if marquee.right < row_left || marquee.left > row_right {
            return Vec::new();
        }
        let gap = self.row_gap.max(0.0);
        let stride = self.row_height + gap;
        if stride <= 0.0 {
            return Vec::new();
        }

        let rel_top = marquee.top - self.pad_top;
        let rel_bottom = marquee.bottom - self.pad_top;
        if rel_bottom < 0.0 {
            return Vec::new();
        }

        let first_f = ((rel_top - self.row_height) / stride).ceil().max(0.0);
        let last_f = (rel_bottom / stride).floor();
        if last_f < 0.0 || !first_f.is_finite() || !last_f.is_finite() {
            return Vec::new();
        }

        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "first_f and last_f are verified finite and non-negative before clamping to row_count"
        )]
        let first = (first_f as usize).min(self.row_count);
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "first_f and last_f are verified finite and non-negative before clamping to row_count"
        )]
        let last = (last_f as usize).min(self.row_count.saturating_sub(1));
        if first > last || first >= self.row_count {
            return Vec::new();
        }

        (first..=last)
            .filter(|&i| self.row_bounds(i).is_some_and(|r| marquee.intersects(&r)))
            .collect()
    }
}

/// Returns `true` when a remote entry is eligible for multi-selection and deletion.
///
/// Parent directory (`..`), current directory (`.`), empty names, and filesystem root (`/`)
/// are strictly excluded.
#[must_use]
pub fn is_selectable_remote_entry(name: &str, path: &str) -> bool {
    let trimmed_name = name.trim();
    if trimmed_name.is_empty() || trimmed_name == "." || trimmed_name == ".." {
        return false;
    }
    let trimmed_path = path.trim().trim_end_matches('/');
    if trimmed_path.is_empty() {
        return false;
    }
    !matches!(trimmed_path.rsplit('/').next(), Some("." | ".."))
}

/// Returns `true` when a local filesystem entry is eligible for multi-selection.
///
/// Parent directory (`..`), current directory (`.`), and empty names are strictly excluded.
#[must_use]
pub fn is_selectable_local_entry(name: &str, path: &Path) -> bool {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        return false;
    }
    !matches!(path.file_name().and_then(|s| s.to_str()), Some("." | ".."))
}

/// Applies Windows File Explorer click semantics (`Click`, `Ctrl/Cmd+Click`, `Shift+Click`,
/// `Ctrl+Shift+Click`) to a selection state given the ordered list of currently visible
/// selectable keys.
///
/// Non-selectable targets (not present in `ordered_selectable`) are safely ignored.
pub fn apply_click_selection<K, S: std::hash::BuildHasher>(
    ordered_selectable: &[K],
    target: &K,
    mods: SelectionModifiers,
    selected: &mut HashSet<K, S>,
    primary: &mut Option<K>,
    anchor: &mut Option<K>,
) -> bool
where
    K: Eq + Hash + Clone,
{
    let Some(target_idx) = ordered_selectable.iter().position(|k| k == target) else {
        return false;
    };

    if mods.range {
        let anchor_idx = anchor
            .as_ref()
            .and_then(|a| ordered_selectable.iter().position(|k| k == a))
            .or_else(|| {
                primary
                    .as_ref()
                    .and_then(|p| ordered_selectable.iter().position(|k| k == p))
            })
            .unwrap_or(target_idx);
        let (lo, hi) = if anchor_idx <= target_idx {
            (anchor_idx, target_idx)
        } else {
            (target_idx, anchor_idx)
        };
        if !mods.toggle {
            selected.clear();
        }
        for key in &ordered_selectable[lo..=hi] {
            selected.insert(key.clone());
        }
        *primary = Some(target.clone());
        if anchor
            .as_ref()
            .is_none_or(|a| !ordered_selectable.contains(a))
        {
            *anchor = Some(ordered_selectable[anchor_idx].clone());
        }
        return true;
    }

    if mods.toggle {
        if selected.contains(target) {
            selected.remove(target);
            *anchor = Some(target.clone());
            if primary.as_ref() == Some(target) {
                *primary = ordered_selectable
                    .iter()
                    .find(|k| selected.contains(*k))
                    .cloned()
                    .or_else(|| selected.iter().next().cloned());
            }
        } else {
            selected.insert(target.clone());
            *primary = Some(target.clone());
            *anchor = Some(target.clone());
        }
        return true;
    }

    // Plain single-click: replace selection and move anchor.
    selected.clear();
    selected.insert(target.clone());
    *primary = Some(target.clone());
    *anchor = Some(target.clone());
    true
}

/// Applies Windows File Explorer right-click semantics on a row:
/// - Right-clicking an **already-selected** item preserves the full multi-selection.
/// - Right-clicking an **unselected** item selects solely that item and updates the anchor.
/// - Right-clicking a non-selectable item (e.g. `..`) returns `false` without mutating selection.
pub fn apply_right_click_selection<K, S: std::hash::BuildHasher>(
    ordered_selectable: &[K],
    target: &K,
    selected: &mut HashSet<K, S>,
    primary: &mut Option<K>,
    anchor: &mut Option<K>,
) -> bool
where
    K: Eq + Hash + Clone,
{
    if !ordered_selectable.contains(target) {
        return false;
    }
    if selected.contains(target) {
        if primary.is_none() {
            *primary = Some(target.clone());
        }
        return true;
    }
    selected.clear();
    selected.insert(target.clone());
    *primary = Some(target.clone());
    *anchor = Some(target.clone());
    true
}

/// Selects every key in `ordered_selectable` (which already excludes `..` / `.`).
pub fn apply_select_all<K, S: std::hash::BuildHasher>(
    ordered_selectable: &[K],
    selected: &mut HashSet<K, S>,
    primary: &mut Option<K>,
    anchor: &mut Option<K>,
) where
    K: Eq + Hash + Clone,
{
    selected.clear();
    for key in ordered_selectable {
        selected.insert(key.clone());
    }
    if primary.as_ref().is_none_or(|p| !selected.contains(p)) {
        *primary = ordered_selectable.first().cloned();
    }
    if anchor.as_ref().is_none_or(|a| !selected.contains(a)) {
        *anchor = ordered_selectable.first().cloned();
    }
}

/// Computes the resulting `(selected_keys, primary, anchor)` after a marquee drag hits
/// `intersected_indices` over `ordered_entries` (where `None` denotes a non-selectable row
/// such as `..`).
pub fn compute_marquee_selection<K, S: std::hash::BuildHasher>(
    ordered_entries: &[Option<K>],
    intersected_indices: &[usize],
    base_selection: &HashSet<K, S>,
    mode: MarqueeSelectionMode,
) -> (Vec<K>, Option<K>, Option<K>)
where
    K: Eq + Hash + Clone,
{
    let mut hit_keys: Vec<K> = Vec::with_capacity(intersected_indices.len());
    let mut hit_set: HashSet<&K> = HashSet::with_capacity(intersected_indices.len());
    for &idx in intersected_indices {
        if let Some(Some(key)) = ordered_entries.get(idx)
            && hit_set.insert(key)
        {
            hit_keys.push(key.clone());
        }
    }

    let mut next_set: HashSet<K> = match mode {
        MarqueeSelectionMode::Replace => hit_keys.iter().cloned().collect(),
        MarqueeSelectionMode::Add => {
            let mut set: HashSet<K> = base_selection.iter().cloned().collect();
            set.extend(hit_keys.iter().cloned());
            set
        }
        MarqueeSelectionMode::Toggle => {
            let mut set: HashSet<K> = base_selection.iter().cloned().collect();
            for key in &hit_keys {
                if !set.remove(key) {
                    set.insert(key.clone());
                }
            }
            set
        }
    };

    // Ensure non-selectable entries can never linger even if somehow present in base_selection.
    let valid_set: HashSet<&K> = ordered_entries.iter().flatten().collect();
    next_set.retain(|k| valid_set.contains(k));

    let ordered_result: Vec<K> = ordered_entries
        .iter()
        .flatten()
        .filter(|k| next_set.contains(*k))
        .cloned()
        .collect();

    let primary = hit_keys
        .iter()
        .rev()
        .find(|k| next_set.contains(*k))
        .cloned()
        .or_else(|| ordered_result.first().cloned());

    let anchor = hit_keys
        .iter()
        .find(|k| next_set.contains(*k))
        .cloned()
        .or_else(|| primary.clone());

    (ordered_result, primary, anchor)
}

/// Prunes any keys not present in `valid_keys` from `selected`, `primary`, and `anchor`.
pub fn prune_selection<K, S1: std::hash::BuildHasher, S2: std::hash::BuildHasher>(
    valid_keys: &HashSet<K, S1>,
    ordered_fallback: &[K],
    selected: &mut HashSet<K, S2>,
    primary: &mut Option<K>,
    anchor: &mut Option<K>,
) where
    K: Eq + Hash + Clone,
{
    selected.retain(|k| valid_keys.contains(k));
    if primary.as_ref().is_none_or(|p| !selected.contains(p)) {
        *primary = ordered_fallback
            .iter()
            .find(|k| selected.contains(*k))
            .cloned()
            .or_else(|| selected.iter().next().cloned());
    }
    if anchor.as_ref().is_none_or(|a| !valid_keys.contains(a)) {
        anchor.clone_from(primary);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn sample_keys() -> Vec<String> {
        vec![
            "/a".into(),
            "/b".into(),
            "/c".into(),
            "/d".into(),
            "/e".into(),
        ]
    }

    #[test]
    fn plain_ctrl_shift_and_ctrl_shift_click_match_explorer_semantics() {
        let keys = sample_keys();
        let mut selected = HashSet::new();
        let mut primary = None;
        let mut anchor = None;

        // 1. Plain click on /b sets selection={/b}, primary=/b, anchor=/b.
        assert!(apply_click_selection(
            &keys,
            &"/b".into(),
            SelectionModifiers::PLAIN,
            &mut selected,
            &mut primary,
            &mut anchor,
        ));
        assert_eq!(selected, HashSet::from(["/b".to_string()]));
        assert_eq!(primary.as_deref(), Some("/b"));
        assert_eq!(anchor.as_deref(), Some("/b"));

        // 2. Shift+Click on /d selects contiguous range /b..=/d and keeps anchor at /b.
        assert!(apply_click_selection(
            &keys,
            &"/d".into(),
            SelectionModifiers::RANGE,
            &mut selected,
            &mut primary,
            &mut anchor,
        ));
        assert_eq!(
            selected,
            HashSet::from(["/b".to_string(), "/c".to_string(), "/d".to_string()])
        );
        assert_eq!(primary.as_deref(), Some("/d"));
        assert_eq!(anchor.as_deref(), Some("/b"));

        // 3. Reverse Shift+Click on /a selects /a..=/b (anchor still /b!).
        assert!(apply_click_selection(
            &keys,
            &"/a".into(),
            SelectionModifiers::RANGE,
            &mut selected,
            &mut primary,
            &mut anchor,
        ));
        assert_eq!(
            selected,
            HashSet::from(["/a".to_string(), "/b".to_string()])
        );
        assert_eq!(primary.as_deref(), Some("/a"));
        assert_eq!(anchor.as_deref(), Some("/b"));

        // 4. Ctrl+Click on /d adds /d and moves anchor to /d.
        assert!(apply_click_selection(
            &keys,
            &"/d".into(),
            SelectionModifiers::TOGGLE,
            &mut selected,
            &mut primary,
            &mut anchor,
        ));
        assert_eq!(
            selected,
            HashSet::from(["/a".to_string(), "/b".to_string(), "/d".to_string()])
        );
        assert_eq!(primary.as_deref(), Some("/d"));
        assert_eq!(anchor.as_deref(), Some("/d"));

        // 5. Ctrl+Shift+Click on /e adds range /d..=/e while preserving /a and /b.
        assert!(apply_click_selection(
            &keys,
            &"/e".into(),
            SelectionModifiers::TOGGLE_RANGE,
            &mut selected,
            &mut primary,
            &mut anchor,
        ));
        assert_eq!(
            selected,
            HashSet::from([
                "/a".to_string(),
                "/b".to_string(),
                "/d".to_string(),
                "/e".to_string()
            ])
        );
        assert_eq!(anchor.as_deref(), Some("/d"));

        // 6. Ctrl+Click on /e toggles /e off and reassigns primary to another selected item.
        assert!(apply_click_selection(
            &keys,
            &"/e".into(),
            SelectionModifiers::TOGGLE,
            &mut selected,
            &mut primary,
            &mut anchor,
        ));
        assert!(!selected.contains("/e"));
        assert_eq!(anchor.as_deref(), Some("/e"));
        assert_eq!(primary.as_deref(), Some("/a"));

        // 7. Plain click on /c collapses selection to {/c}.
        assert!(apply_click_selection(
            &keys,
            &"/c".into(),
            SelectionModifiers::PLAIN,
            &mut selected,
            &mut primary,
            &mut anchor,
        ));
        assert_eq!(selected, HashSet::from(["/c".to_string()]));
        assert_eq!(primary.as_deref(), Some("/c"));
        assert_eq!(anchor.as_deref(), Some("/c"));
    }

    #[test]
    fn right_click_preserves_multi_selection_or_selects_unselected_item() {
        let keys = sample_keys();
        let mut selected = HashSet::from(["/a".to_string(), "/c".to_string()]);
        let mut primary = Some("/c".to_string());
        let mut anchor = Some("/a".to_string());

        // Right-clicking already selected /a preserves {/a, /c}.
        assert!(apply_right_click_selection(
            &keys,
            &"/a".into(),
            &mut selected,
            &mut primary,
            &mut anchor,
        ));
        assert_eq!(
            selected,
            HashSet::from(["/a".to_string(), "/c".to_string()])
        );

        // Right-clicking unselected /d replaces selection with {/d} and updates anchor.
        assert!(apply_right_click_selection(
            &keys,
            &"/d".into(),
            &mut selected,
            &mut primary,
            &mut anchor,
        ));
        assert_eq!(selected, HashSet::from(["/d".to_string()]));
        assert_eq!(primary.as_deref(), Some("/d"));
        assert_eq!(anchor.as_deref(), Some("/d"));

        // Right-clicking non-selectable item (e.g. "..") does not mutate selection.
        assert!(!apply_right_click_selection(
            &keys,
            &"/..".into(),
            &mut selected,
            &mut primary,
            &mut anchor,
        ));
        assert_eq!(selected, HashSet::from(["/d".to_string()]));
    }

    #[test]
    fn parent_directory_and_root_entries_are_never_selectable() {
        assert!(!is_selectable_remote_entry("..", "/var/.."));
        assert!(!is_selectable_remote_entry(".", "/var/."));
        assert!(!is_selectable_remote_entry("anything", "/"));
        assert!(!is_selectable_remote_entry("anything", "/var/.."));
        assert!(!is_selectable_remote_entry("   ", "/var/foo"));
        assert!(is_selectable_remote_entry(".env", "/var/.env"));
        assert!(is_selectable_remote_entry("..hidden", "/var/..hidden"));
        assert!(is_selectable_remote_entry("notes.txt", "/var/notes.txt"));

        assert!(!is_selectable_local_entry("..", &PathBuf::from("/tmp/..")));
        assert!(!is_selectable_local_entry(".", &PathBuf::from("/tmp/.")));
        assert!(is_selectable_local_entry(
            ".gitignore",
            &PathBuf::from("/tmp/.gitignore")
        ));
    }

    #[test]
    fn uniform_list_marquee_intersection_handles_all_drag_directions_and_gaps() {
        let layout = UniformListLayout {
            pad_left: 4.0,
            pad_right: 4.0,
            pad_top: 2.0,
            list_width: 300.0,
            row_height: 28.0,
            row_gap: 2.0,
            row_count: 5,
        };
        // Rows occupy:
        // 0: [2, 30]
        // 1: [32, 60]
        // 2: [62, 90]
        // 3: [92, 120]
        // 4: [122, 150]

        // Down-right drag covering rows 1..=3.
        let r1 = ContentRect::from_points(50.0, 40.0, 200.0, 100.0);
        assert_eq!(layout.intersecting_rows(&r1), vec![1, 2, 3]);

        // Up-left reverse drag covering the exact same rows.
        let r2 = ContentRect::from_points(200.0, 100.0, 50.0, 40.0);
        assert_eq!(layout.intersecting_rows(&r2), vec![1, 2, 3]);

        // Drag strictly inside the 2px gap between row 0 (ends 30) and row 1 (starts 32).
        let gap_rect = ContentRect::from_points(20.0, 30.5, 100.0, 31.5);
        assert_eq!(layout.intersecting_rows(&gap_rect), Vec::<usize>::new());

        // Drag starting below all rows upward into row 4.
        let upward = ContentRect::from_points(120.0, 240.0, 80.0, 140.0);
        assert_eq!(layout.intersecting_rows(&upward), vec![4]);

        // Drag strictly outside horizontal row bounds (in left padding 0..3).
        let outside_x = ContentRect::from_points(0.0, 10.0, 3.0, 80.0);
        assert_eq!(layout.intersecting_rows(&outside_x), Vec::<usize>::new());
    }

    #[test]
    fn marquee_selection_modes_replace_add_toggle_and_exclude_non_selectable() {
        // Row 0 is None (simulating a `..` parent row), rows 1..=4 are selectable.
        let rows: Vec<Option<String>> = vec![
            None,
            Some("/a".into()),
            Some("/b".into()),
            Some("/c".into()),
            Some("/d".into()),
        ];
        let base = HashSet::from(["/a".to_string(), "/b".to_string()]);

        // Replace across rows 0, 1, 2 -> skips row 0 (`..`), selects /a and /b.
        let (res, primary, anchor) =
            compute_marquee_selection(&rows, &[0, 1, 2], &base, MarqueeSelectionMode::Replace);
        assert_eq!(res, vec!["/a".to_string(), "/b".to_string()]);
        assert_eq!(primary.as_deref(), Some("/b"));
        assert_eq!(anchor.as_deref(), Some("/a"));

        // Toggle (Ctrl+drag) across rows 2, 3 -> toggles /b OFF, toggles /c ON -> {/a, /c}.
        let (res_tog, _, _) =
            compute_marquee_selection(&rows, &[2, 3], &base, MarqueeSelectionMode::Toggle);
        assert_eq!(res_tog, vec!["/a".to_string(), "/c".to_string()]);

        // Add (Shift+drag) across rows 2, 3 -> keeps /a, /b and adds /c -> {/a, /b, /c}.
        let (res_add, _, _) =
            compute_marquee_selection(&rows, &[2, 3], &base, MarqueeSelectionMode::Add);
        assert_eq!(
            res_add,
            vec!["/a".to_string(), "/b".to_string(), "/c".to_string()]
        );
    }
}
