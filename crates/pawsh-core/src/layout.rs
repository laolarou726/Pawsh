use crate::id::{PaneId, SessionId};
use serde::{Deserialize, Serialize};

/// Orientation of a split container in [`LayoutNode`].
///
/// - [`SplitDirection::Horizontal`]: children laid out side-by-side (`first | second`).
/// - [`SplitDirection::Vertical`]: children laid out stacked (`first / second`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SplitDirection {
    /// Side-by-side (left / right) split with a vertical divider bar.
    Horizontal,
    /// Stacked (top / bottom) split with a horizontal divider bar.
    Vertical,
}

/// Cardinal spatial direction for geometric pane navigation and boundary resizing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpatialDirection {
    Up,
    Down,
    Left,
    Right,
}

impl SpatialDirection {
    /// Returns the split container orientation whose divider separates panes along this direction.
    #[inline]
    pub const fn split_axis(self) -> SplitDirection {
        match self {
            Self::Left | Self::Right => SplitDirection::Horizontal,
            Self::Up | Self::Down => SplitDirection::Vertical,
        }
    }
}

/// Normalized bounding box of a leaf pane inside `[0.0, 1.0] × [0.0, 1.0]` tab-viewport space.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PaneRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl PaneRect {
    pub const UNIT: Self = Self {
        x: 0.0,
        y: 0.0,
        width: 1.0,
        height: 1.0,
    };

    #[inline]
    pub const fn left(self) -> f32 {
        self.x
    }

    #[inline]
    pub const fn right(self) -> f32 {
        self.x + self.width
    }

    #[inline]
    pub const fn top(self) -> f32 {
        self.y
    }

    #[inline]
    pub const fn bottom(self) -> f32 {
        self.y + self.height
    }

    #[inline]
    pub const fn center(self) -> (f32, f32) {
        (self.x + self.width * 0.5, self.y + self.height * 0.5)
    }

    #[inline]
    pub const fn area(self) -> f32 {
        self.width * self.height
    }
}

/// Leaf pane identity paired with its normalized [`PaneRect`] geometry.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PaneBounds {
    pub pane_id: PaneId,
    pub session_id: SessionId,
    pub rect: PaneRect,
}

/// Pane identity extracted when breaking a pane out of a split layout tree.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ExtractedPane {
    pub pane_id: PaneId,
    pub session_id: SessionId,
}

/// Recursive binary tree describing the split-pane layout inside a tab.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum LayoutNode {
    Leaf {
        pane_id: PaneId,
        session_id: SessionId,
    },
    Split {
        direction: SplitDirection,
        /// Fraction of space given to `first` in `0.1..=0.9`.
        ratio: f32,
        first: Box<LayoutNode>,
        second: Box<LayoutNode>,
    },
}

impl LayoutNode {
    pub const MIN_RATIO: f32 = 0.1;
    pub const MAX_RATIO: f32 = 0.9;

    pub fn leaf(pane_id: PaneId, session_id: SessionId) -> Self {
        Self::Leaf {
            pane_id,
            session_id,
        }
    }

    /// Collect all leaf [`PaneId`]s in left-to-right / top-to-bottom DFS order.
    pub fn pane_ids(&self) -> Vec<PaneId> {
        let mut out = Vec::new();
        self.collect_panes(&mut out);
        out
    }

    fn collect_panes(&self, out: &mut Vec<PaneId>) {
        match self {
            Self::Leaf { pane_id, .. } => out.push(*pane_id),
            Self::Split { first, second, .. } => {
                first.collect_panes(out);
                second.collect_panes(out);
            }
        }
    }

    /// Total number of leaf panes in this layout tree.
    pub fn pane_count(&self) -> usize {
        match self {
            Self::Leaf { .. } => 1,
            Self::Split { first, second, .. } => first.pane_count() + second.pane_count(),
        }
    }

    pub fn contains_pane(&self, target: PaneId) -> bool {
        match self {
            Self::Leaf { pane_id, .. } => *pane_id == target,
            Self::Split { first, second, .. } => {
                first.contains_pane(target) || second.contains_pane(target)
            }
        }
    }

    pub fn session_for_pane(&self, target: PaneId) -> Option<SessionId> {
        match self {
            Self::Leaf {
                pane_id,
                session_id,
            } if *pane_id == target => Some(*session_id),
            Self::Leaf { .. } => None,
            Self::Split { first, second, .. } => first
                .session_for_pane(target)
                .or_else(|| second.session_for_pane(target)),
        }
    }

    /// Splits the leaf matching `target` into a 50/50 split with `new_pane`/`new_session`
    /// as the second child. Returns `true` if `target` was found and split.
    pub fn split_pane(
        &mut self,
        target: PaneId,
        direction: SplitDirection,
        new_pane: PaneId,
        new_session: SessionId,
    ) -> bool {
        match self {
            Self::Leaf {
                pane_id,
                session_id,
            } if *pane_id == target => {
                let existing = Self::Leaf {
                    pane_id: *pane_id,
                    session_id: *session_id,
                };
                let added = Self::Leaf {
                    pane_id: new_pane,
                    session_id: new_session,
                };
                *self = Self::Split {
                    direction,
                    ratio: 0.5,
                    first: Box::new(existing),
                    second: Box::new(added),
                };
                true
            }
            Self::Leaf { .. } => false,
            Self::Split { first, second, .. } => {
                first.split_pane(target, direction, new_pane, new_session)
                    || second.split_pane(target, direction, new_pane, new_session)
            }
        }
    }

    /// Splits the leaf matching `target` into a 50/50 split placing `inserted` on the chosen
    /// cardinal `side` of `target`.
    ///
    /// - [`SpatialDirection::Left`]: `Horizontal` split with `inserted` on the left (`first`)
    /// - [`SpatialDirection::Right`]: `Horizontal` split with `inserted` on the right (`second`)
    /// - [`SpatialDirection::Up`]: `Vertical` split with `inserted` on top (`first`)
    /// - [`SpatialDirection::Down`]: `Vertical` split with `inserted` on bottom (`second`)
    ///
    /// Returns `Ok(())` if `target` was found and split, or `Err(inserted)` without mutating
    /// the tree if `target` was absent.
    pub fn split_pane_with_subtree(
        &mut self,
        target: PaneId,
        side: SpatialDirection,
        inserted: Self,
    ) -> Result<(), Self> {
        match self {
            Self::Leaf {
                pane_id,
                session_id,
            } if *pane_id == target => {
                let existing = Self::Leaf {
                    pane_id: *pane_id,
                    session_id: *session_id,
                };
                let (direction, first, second) = match side {
                    SpatialDirection::Left => (SplitDirection::Horizontal, inserted, existing),
                    SpatialDirection::Right => (SplitDirection::Horizontal, existing, inserted),
                    SpatialDirection::Up => (SplitDirection::Vertical, inserted, existing),
                    SpatialDirection::Down => (SplitDirection::Vertical, existing, inserted),
                };
                *self = Self::Split {
                    direction,
                    ratio: 0.5,
                    first: Box::new(first),
                    second: Box::new(second),
                };
                Ok(())
            }
            Self::Leaf { .. } => Err(inserted),
            Self::Split { first, second, .. } => {
                match first.split_pane_with_subtree(target, side, inserted) {
                    Ok(()) => Ok(()),
                    Err(returned) => second.split_pane_with_subtree(target, side, returned),
                }
            }
        }
    }

    /// Removes `target` from the tree, collapsing its parent split if needed.
    ///
    /// Returns:
    /// - `None` if `target` was not found in the tree (tree unchanged),
    /// - `Some(None)` if `target` was the only pane (root leaf removed),
    /// - `Some(Some(new_root))` with the updated tree after removal.
    #[allow(
        clippy::option_option,
        reason = "tri-state return: None = not found, Some(None) = root removed, Some(Some(tree)) = updated tree"
    )]
    pub fn remove_pane(self, target: PaneId) -> Option<Option<Self>> {
        match self {
            Self::Leaf { pane_id, .. } => {
                if pane_id == target {
                    Some(None)
                } else {
                    None
                }
            }
            Self::Split {
                direction,
                ratio,
                first,
                second,
            } => {
                if first.contains_pane(target) {
                    match first.remove_pane(target)? {
                        None => Some(Some(*second)),
                        Some(new_first) => Some(Some(Self::Split {
                            direction,
                            ratio,
                            first: Box::new(new_first),
                            second,
                        })),
                    }
                } else if second.contains_pane(target) {
                    match second.remove_pane(target)? {
                        None => Some(Some(*first)),
                        Some(new_second) => Some(Some(Self::Split {
                            direction,
                            ratio,
                            first,
                            second: Box::new(new_second),
                        })),
                    }
                } else {
                    None
                }
            }
        }
    }

    /// Updates the split ratio at the given binary path (`false` = first, `true` = second).
    pub fn set_ratio_at_path(&mut self, path: &[bool], new_ratio: f32) -> bool {
        match (self, path.split_first()) {
            (Self::Split { ratio, .. }, None) => {
                *ratio = new_ratio.clamp(Self::MIN_RATIO, Self::MAX_RATIO);
                true
            }
            (Self::Split { first, second, .. }, Some((go_second, rest))) => {
                if *go_second {
                    second.set_ratio_at_path(rest, new_ratio)
                } else {
                    first.set_ratio_at_path(rest, new_ratio)
                }
            }
            _ => false,
        }
    }

    /// Returns the next pane in cyclical DFS order after `current`.
    pub fn next_pane(&self, current: PaneId) -> Option<PaneId> {
        let panes = self.pane_ids();
        if panes.is_empty() {
            return None;
        }
        let idx = panes.iter().position(|&p| p == current)?;
        Some(panes[(idx + 1) % panes.len()])
    }

    /// Returns the previous pane in cyclical DFS order before `current`.
    pub fn prev_pane(&self, current: PaneId) -> Option<PaneId> {
        let panes = self.pane_ids();
        if panes.is_empty() {
            return None;
        }
        let idx = panes.iter().position(|&p| p == current)?;
        Some(panes[(idx + panes.len() - 1) % panes.len()])
    }

    /// Computes normalized `[0.0, 1.0] × [0.0, 1.0]` bounding boxes for all leaf panes in DFS order.
    pub fn compute_bounds(&self) -> Vec<PaneBounds> {
        let mut out = Vec::with_capacity(self.pane_count());
        self.collect_bounds(PaneRect::UNIT, &mut out);
        out
    }

    fn collect_bounds(&self, rect: PaneRect, out: &mut Vec<PaneBounds>) {
        match self {
            Self::Leaf {
                pane_id,
                session_id,
            } => out.push(PaneBounds {
                pane_id: *pane_id,
                session_id: *session_id,
                rect,
            }),
            Self::Split {
                direction,
                ratio,
                first,
                second,
            } => {
                let r = if ratio.is_finite() {
                    ratio.clamp(Self::MIN_RATIO, Self::MAX_RATIO)
                } else {
                    0.5
                };
                let (first_rect, second_rect) = match direction {
                    SplitDirection::Horizontal => {
                        let first_w = rect.width * r;
                        (
                            PaneRect {
                                x: rect.x,
                                y: rect.y,
                                width: first_w,
                                height: rect.height,
                            },
                            PaneRect {
                                x: rect.x + first_w,
                                y: rect.y,
                                width: rect.width - first_w,
                                height: rect.height,
                            },
                        )
                    }
                    SplitDirection::Vertical => {
                        let first_h = rect.height * r;
                        (
                            PaneRect {
                                x: rect.x,
                                y: rect.y,
                                width: rect.width,
                                height: first_h,
                            },
                            PaneRect {
                                x: rect.x,
                                y: rect.y + first_h,
                                width: rect.width,
                                height: rect.height - first_h,
                            },
                        )
                    }
                };
                first.collect_bounds(first_rect, out);
                second.collect_bounds(second_rect, out);
            }
        }
    }

    /// Returns the normalized [`PaneRect`] of `target`, if present in this tree.
    pub fn pane_rect(&self, target: PaneId) -> Option<PaneRect> {
        self.compute_bounds()
            .into_iter()
            .find(|b| b.pane_id == target)
            .map(|b| b.rect)
    }

    /// Finds the spatially adjacent neighbor pane in `direction` from `current`.
    ///
    /// Prefers panes touching or closest along the primary axis that share overlap along the
    /// perpendicular axis, breaking ties by perpendicular proximity to `current`'s center.
    pub fn neighbor_in_direction(
        &self,
        current: PaneId,
        direction: SpatialDirection,
    ) -> Option<PaneId> {
        const EPS: f32 = 1e-4;
        let bounds = self.compute_bounds();
        let src = bounds.iter().find(|b| b.pane_id == current)?.rect;
        let (src_cx, src_cy) = src.center();

        let mut best: Option<(PaneId, f32, bool, f32, f32)> = None;

        for cand in &bounds {
            if cand.pane_id == current {
                continue;
            }
            let r = cand.rect;
            let (cand_cx, cand_cy) = r.center();

            let (primary_gap, perp_overlap, perp_dist) = match direction {
                SpatialDirection::Right => {
                    if r.left() < src.right() - EPS {
                        continue;
                    }
                    let gap = (r.left() - src.right()).max(0.0);
                    let overlap = (src.bottom().min(r.bottom()) - src.top().max(r.top())).max(0.0);
                    let dist = (cand_cy - src_cy).abs();
                    (gap, overlap, dist)
                }
                SpatialDirection::Left => {
                    if r.right() > src.left() + EPS {
                        continue;
                    }
                    let gap = (src.left() - r.right()).max(0.0);
                    let overlap = (src.bottom().min(r.bottom()) - src.top().max(r.top())).max(0.0);
                    let dist = (cand_cy - src_cy).abs();
                    (gap, overlap, dist)
                }
                SpatialDirection::Down => {
                    if r.top() < src.bottom() - EPS {
                        continue;
                    }
                    let gap = (r.top() - src.bottom()).max(0.0);
                    let overlap = (src.right().min(r.right()) - src.left().max(r.left())).max(0.0);
                    let dist = (cand_cx - src_cx).abs();
                    (gap, overlap, dist)
                }
                SpatialDirection::Up => {
                    if r.bottom() > src.top() + EPS {
                        continue;
                    }
                    let gap = (src.top() - r.bottom()).max(0.0);
                    let overlap = (src.right().min(r.right()) - src.left().max(r.left())).max(0.0);
                    let dist = (cand_cx - src_cx).abs();
                    (gap, overlap, dist)
                }
            };

            let has_overlap = perp_overlap > EPS;
            let is_better = match best {
                None => true,
                Some((_, best_gap, best_has_overlap, best_dist, best_overlap)) => {
                    if has_overlap != best_has_overlap {
                        has_overlap
                    } else if (primary_gap - best_gap).abs() > EPS {
                        primary_gap < best_gap
                    } else if (perp_dist - best_dist).abs() > EPS {
                        perp_dist < best_dist
                    } else {
                        perp_overlap > best_overlap
                    }
                }
            };

            if is_better {
                best = Some((
                    cand.pane_id,
                    primary_gap,
                    has_overlap,
                    perp_dist,
                    perp_overlap,
                ));
            }
        }

        best.map(|(id, _, _, _, _)| id)
    }

    /// Returns the binary tree path (`false` = `first`, `true` = `second`) from the root
    /// to leaf `target`, if present.
    pub fn split_path_for_pane(&self, target: PaneId) -> Option<Vec<bool>> {
        let mut path = Vec::new();
        if self.find_path(target, &mut path) {
            Some(path)
        } else {
            None
        }
    }

    fn find_path(&self, target: PaneId, path: &mut Vec<bool>) -> bool {
        match self {
            Self::Leaf { pane_id, .. } => *pane_id == target,
            Self::Split { first, second, .. } => {
                path.push(false);
                if first.find_path(target, path) {
                    return true;
                }
                path.pop();
                path.push(true);
                if second.find_path(target, path) {
                    return true;
                }
                path.pop();
                false
            }
        }
    }

    /// Shifts the active split boundary associated with `target` toward `direction` by `delta`
    /// (in normalized ratio units, clamped to [`Self::MIN_RATIO`]..=[`Self::MAX_RATIO`]).
    ///
    /// Prefers the nearest ancestor split along `direction.split_axis()` where `target` resides
    /// in the `first` child (moving its right/bottom border), falling back to the nearest
    /// same-axis ancestor where `target` resides in `second` (moving its left/top border).
    /// Returns `true` if a matching split boundary was found and its ratio changed.
    pub fn resize_pane(&mut self, target: PaneId, direction: SpatialDirection, delta: f32) -> bool {
        self.resize_pane_with_path(target, direction, delta)
            .is_some()
    }

    /// Shifts the active split boundary associated with `target` toward `direction` by `delta`,
    /// returning the mutated `(path, new_ratio)` pair if a matching split boundary changed.
    pub fn resize_pane_with_path(
        &mut self,
        target: PaneId,
        direction: SpatialDirection,
        delta: f32,
    ) -> Option<(Vec<bool>, f32)> {
        if !delta.is_finite() || delta.abs() <= f32::EPSILON {
            return None;
        }
        let axis = direction.split_axis();
        let ancestors = self.collect_axis_ancestors(target, axis)?;
        if ancestors.is_empty() {
            return None;
        }

        // Prefer the nearest ancestor where `target` is in `first` (`go_second == false`);
        // otherwise use the nearest same-axis ancestor (`go_second == true`).
        let path = ancestors
            .iter()
            .rev()
            .find(|(_, go_second)| !*go_second)
            .or_else(|| ancestors.last())
            .map(|(p, _)| p.clone())?;

        let signed = match direction {
            SpatialDirection::Right | SpatialDirection::Down => delta.abs(),
            SpatialDirection::Left | SpatialDirection::Up => -delta.abs(),
        };
        let next = self.adjust_ratio_at_path(&path, signed)?;
        Some((path, next))
    }

    /// Grows (`delta > 0.0`) or shrinks (`delta < 0.0`) `target` along `axis` by adjusting
    /// its nearest ancestor split of orientation `axis`.
    ///
    /// Returns `true` if a matching split ancestor was found and its ratio changed.
    pub fn resize_pane_axis(&mut self, target: PaneId, axis: SplitDirection, delta: f32) -> bool {
        self.resize_pane_axis_with_path(target, axis, delta)
            .is_some()
    }

    /// Grows (`delta > 0.0`) or shrinks (`delta < 0.0`) `target` along `axis`, returning the
    /// mutated `(path, new_ratio)` pair if a matching split ancestor changed.
    pub fn resize_pane_axis_with_path(
        &mut self,
        target: PaneId,
        axis: SplitDirection,
        delta: f32,
    ) -> Option<(Vec<bool>, f32)> {
        if !delta.is_finite() || delta.abs() <= f32::EPSILON {
            return None;
        }
        let ancestors = self.collect_axis_ancestors(target, axis)?;
        let (path, go_second) = ancestors.last()?;
        // Growing `first` increases `ratio`; growing `second` decreases `ratio`.
        let signed = if *go_second { -delta } else { delta };
        let path = path.clone();
        let next = self.adjust_ratio_at_path(&path, signed)?;
        Some((path, next))
    }

    fn collect_axis_ancestors(
        &self,
        target: PaneId,
        axis: SplitDirection,
    ) -> Option<Vec<(Vec<bool>, bool)>> {
        let full_path = self.split_path_for_pane(target)?;
        let mut out = Vec::new();
        let mut cursor = self;
        let mut prefix = Vec::new();
        for &go_second in &full_path {
            match cursor {
                Self::Split {
                    direction,
                    first,
                    second,
                    ..
                } => {
                    if *direction == axis {
                        out.push((prefix.clone(), go_second));
                    }
                    prefix.push(go_second);
                    cursor = if go_second { second } else { first };
                }
                Self::Leaf { .. } => break,
            }
        }
        Some(out)
    }

    fn adjust_ratio_at_path(&mut self, path: &[bool], signed_delta: f32) -> Option<f32> {
        match (self, path.split_first()) {
            (Self::Split { ratio, .. }, None) => {
                let prev = *ratio;
                let next = (*ratio + signed_delta).clamp(Self::MIN_RATIO, Self::MAX_RATIO);
                *ratio = next;
                ((next - prev).abs() > f32::EPSILON).then_some(next)
            }
            (Self::Split { first, second, .. }, Some((go_second, rest))) => {
                if *go_second {
                    second.adjust_ratio_at_path(rest, signed_delta)
                } else {
                    first.adjust_ratio_at_path(rest, signed_delta)
                }
            }
            _ => None,
        }
    }

    /// Recursively equalizes split ratios so sibling panes stacked or placed side-by-side
    /// along each split axis receive equal proportional widths/heights.
    pub fn equalize(&mut self) {
        let _ = self.equalize_with_changes();
    }

    /// Recursively equalizes split ratios and returns every mutated `(path, new_ratio)` pair
    /// in a single tree traversal (avoiding redundant pre/post tree diff walks).
    pub fn equalize_with_changes(&mut self) -> Vec<(Vec<bool>, f32)> {
        let mut path = Vec::new();
        let mut changed = Vec::new();
        self.equalize_walk(&mut path, &mut changed);
        changed
    }

    fn equalize_walk(&mut self, path: &mut Vec<bool>, changed: &mut Vec<(Vec<bool>, f32)>) {
        if let Self::Split {
            direction,
            ratio,
            first,
            second,
        } = self
        {
            let w1 = first.count_along_axis(*direction) as f32;
            let w2 = second.count_along_axis(*direction) as f32;
            let total = (w1 + w2).max(1.0);
            let prev = *ratio;
            let next = (w1 / total).clamp(Self::MIN_RATIO, Self::MAX_RATIO);
            *ratio = next;
            if (next - prev).abs() > 1e-6 {
                changed.push((path.clone(), next));
            }
            path.push(false);
            first.equalize_walk(path, changed);
            path.pop();
            path.push(true);
            second.equalize_walk(path, changed);
            path.pop();
        }
    }

    fn count_along_axis(&self, axis: SplitDirection) -> usize {
        match self {
            Self::Split {
                direction,
                first,
                second,
                ..
            } if *direction == axis => first.count_along_axis(axis) + second.count_along_axis(axis),
            Self::Leaf { .. } | Self::Split { .. } => 1,
        }
    }

    /// Swaps the leaf positions of panes `a` and `b` (including their bound [`SessionId`]s).
    ///
    /// Returns `true` if both panes existed in the tree (including `a == b`), or `false`
    /// without mutating the tree if either pane was absent.
    pub fn swap_panes(&mut self, a: PaneId, b: PaneId) -> bool {
        if a == b {
            return self.contains_pane(a);
        }
        let (Some(sess_a), Some(sess_b)) = (self.session_for_pane(a), self.session_for_pane(b))
        else {
            return false;
        };
        self.swap_leaves_in_place(a, sess_a, b, sess_b);
        true
    }

    fn swap_leaves_in_place(&mut self, a: PaneId, sess_a: SessionId, b: PaneId, sess_b: SessionId) {
        match self {
            Self::Leaf {
                pane_id,
                session_id,
            } => {
                if *pane_id == a {
                    *pane_id = b;
                    *session_id = sess_b;
                } else if *pane_id == b {
                    *pane_id = a;
                    *session_id = sess_a;
                }
            }
            Self::Split { first, second, .. } => {
                first.swap_leaves_in_place(a, sess_a, b, sess_b);
                second.swap_leaves_in_place(a, sess_a, b, sess_b);
            }
        }
    }

    /// Rotates all leaf panes in the split tree one position clockwise (right-cyclic shift in
    /// tree order: the last leaf moves into the first slot, preserving split geometry and ratios).
    ///
    /// Returns `true` when at least two panes rotated, or `false` for a single-pane tree.
    pub fn rotate_clockwise(&mut self) -> bool {
        self.rotate_leaves(true)
    }

    /// Rotates all leaf panes in the split tree one position counter-clockwise (left-cyclic shift
    /// in tree order: exact inverse of [`Self::rotate_clockwise`]).
    ///
    /// Returns `true` when at least two panes rotated, or `false` for a single-pane tree.
    pub fn rotate_counter_clockwise(&mut self) -> bool {
        self.rotate_leaves(false)
    }

    fn rotate_leaves(&mut self, clockwise: bool) -> bool {
        let mut leaves = Vec::new();
        self.collect_leaf_pairs(&mut leaves);
        if leaves.len() <= 1 {
            return false;
        }
        if clockwise {
            leaves.rotate_right(1);
        } else {
            leaves.rotate_left(1);
        }
        let mut idx = 0usize;
        self.write_leaf_pairs(&leaves, &mut idx);
        true
    }

    fn collect_leaf_pairs(&self, out: &mut Vec<(PaneId, SessionId)>) {
        match self {
            Self::Leaf {
                pane_id,
                session_id,
            } => out.push((*pane_id, *session_id)),
            Self::Split { first, second, .. } => {
                first.collect_leaf_pairs(out);
                second.collect_leaf_pairs(out);
            }
        }
    }

    fn write_leaf_pairs(&mut self, pairs: &[(PaneId, SessionId)], idx: &mut usize) {
        match self {
            Self::Leaf {
                pane_id,
                session_id,
            } => {
                if let Some(&(next_pane, next_session)) = pairs.get(*idx) {
                    *pane_id = next_pane;
                    *session_id = next_session;
                }
                *idx += 1;
            }
            Self::Split { first, second, .. } => {
                first.write_leaf_pairs(pairs, idx);
                second.write_leaf_pairs(pairs, idx);
            }
        }
    }

    /// Removes `target` from the tree for break-pane operations, returning the extracted
    /// [`ExtractedPane`] and the collapsed remaining layout tree (`None` if `target` was
    /// the sole root pane). Returns `Err(self)` untouched if `target` was not found.
    pub fn extract_pane(self, target: PaneId) -> Result<(ExtractedPane, Option<Self>), Self> {
        let Some(session_id) = self.session_for_pane(target) else {
            return Err(self);
        };
        let extracted = ExtractedPane {
            pane_id: target,
            session_id,
        };
        match self.remove_pane(target) {
            Some(remaining) => Ok((extracted, remaining)),
            None => unreachable!("pane presence verified before removal"),
        }
    }

    /// Convenience wrapper around [`Self::extract_pane`] returning `Option<(ExtractedPane, Option<Self>)>`.
    pub fn remove_and_extract(self, target: PaneId) -> Option<(ExtractedPane, Option<Self>)> {
        self.extract_pane(target).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_and_remove_collapses_tree() {
        let p1 = PaneId::new();
        let s1 = SessionId::new();
        let p2 = PaneId::new();
        let s2 = SessionId::new();
        let p3 = PaneId::new();
        let s3 = SessionId::new();

        let mut tree = LayoutNode::leaf(p1, s1);
        assert_eq!(tree.pane_count(), 1);
        assert!(tree.split_pane(p1, SplitDirection::Horizontal, p2, s2));
        assert!(tree.split_pane(p2, SplitDirection::Vertical, p3, s3));
        assert_eq!(tree.pane_ids(), vec![p1, p2, p3]);
        assert_eq!(tree.next_pane(p1), Some(p2));
        assert_eq!(tree.prev_pane(p1), Some(p3));
        assert_eq!(tree.session_for_pane(p3), Some(s3));

        // Remove p2 -> p3 replaces the inner split
        let tree = tree.remove_pane(p2).unwrap().unwrap();
        assert_eq!(tree.pane_ids(), vec![p1, p3]);
        // Remove p1 -> p3 becomes root leaf
        let tree = tree.remove_pane(p1).unwrap().unwrap();
        assert_eq!(tree, LayoutNode::leaf(p3, s3));
        // Remove p3 -> empty
        assert_eq!(tree.remove_pane(p3), Some(None));
    }

    #[test]
    fn ratio_clamps_to_safe_bounds() {
        let p1 = PaneId::new();
        let p2 = PaneId::new();
        let mut tree = LayoutNode::leaf(p1, SessionId::new());
        tree.split_pane(p1, SplitDirection::Horizontal, p2, SessionId::new());
        assert!(tree.set_ratio_at_path(&[], 0.99));
        match tree {
            LayoutNode::Split { ratio, .. } => {
                assert!((ratio - LayoutNode::MAX_RATIO).abs() < 1e-6);
            }
            LayoutNode::Leaf { .. } => panic!("expected split"),
        }
    }

    #[test]
    fn compute_bounds_and_spatial_neighbors_on_grid_and_asymmetric_splits() {
        // Layout:
        // +------+------+
        // |      |  p2  |
        // |  p1  +------+
        // |      |  p3  |
        // +------+------+
        let p1 = PaneId::new();
        let p2 = PaneId::new();
        let p3 = PaneId::new();
        let mut tree = LayoutNode::leaf(p1, SessionId::new());
        assert!(tree.split_pane(p1, SplitDirection::Horizontal, p2, SessionId::new()));
        assert!(tree.split_pane(p2, SplitDirection::Vertical, p3, SessionId::new()));

        let bounds = tree.compute_bounds();
        assert_eq!(bounds.len(), 3);
        let r1 = tree.pane_rect(p1).unwrap();
        let r2 = tree.pane_rect(p2).unwrap();
        let r3 = tree.pane_rect(p3).unwrap();
        assert!((r1.width - 0.5).abs() < 1e-5 && (r1.height - 1.0).abs() < 1e-5);
        assert!(
            (r2.x - 0.5).abs() < 1e-5
                && (r2.y - 0.0).abs() < 1e-5
                && (r2.height - 0.5).abs() < 1e-5
        );
        assert!(
            (r3.x - 0.5).abs() < 1e-5
                && (r3.y - 0.5).abs() < 1e-5
                && (r3.height - 0.5).abs() < 1e-5
        );

        // Directional navigation
        assert_eq!(
            tree.neighbor_in_direction(p2, SpatialDirection::Left),
            Some(p1)
        );
        assert_eq!(
            tree.neighbor_in_direction(p3, SpatialDirection::Left),
            Some(p1)
        );
        assert_eq!(
            tree.neighbor_in_direction(p2, SpatialDirection::Down),
            Some(p3)
        );
        assert_eq!(
            tree.neighbor_in_direction(p3, SpatialDirection::Up),
            Some(p2)
        );
        assert_eq!(tree.neighbor_in_direction(p1, SpatialDirection::Left), None);
        assert_eq!(tree.neighbor_in_direction(p2, SpatialDirection::Up), None);
        assert_eq!(tree.neighbor_in_direction(p3, SpatialDirection::Down), None);
        // p1 -> Right picks one of the touching right-side panes (p2 or p3)
        let right_of_p1 = tree.neighbor_in_direction(p1, SpatialDirection::Right);
        assert!(right_of_p1 == Some(p2) || right_of_p1 == Some(p3));

        // 2x2 grid: split p1 vertically into p1 / p4
        let p4 = PaneId::new();
        assert!(tree.split_pane(p1, SplitDirection::Vertical, p4, SessionId::new()));
        assert_eq!(
            tree.neighbor_in_direction(p1, SpatialDirection::Right),
            Some(p2)
        );
        assert_eq!(
            tree.neighbor_in_direction(p4, SpatialDirection::Right),
            Some(p3)
        );
        assert_eq!(
            tree.neighbor_in_direction(p2, SpatialDirection::Left),
            Some(p1)
        );
        assert_eq!(
            tree.neighbor_in_direction(p3, SpatialDirection::Left),
            Some(p4)
        );
        assert_eq!(
            tree.neighbor_in_direction(p1, SpatialDirection::Down),
            Some(p4)
        );
        assert_eq!(
            tree.neighbor_in_direction(p4, SpatialDirection::Up),
            Some(p1)
        );
    }

    #[test]
    fn keyboard_resize_equalize_swap_and_extract() {
        let p1 = PaneId::new();
        let s1 = SessionId::new();
        let p2 = PaneId::new();
        let s2 = SessionId::new();
        let p3 = PaneId::new();
        let s3 = SessionId::new();

        // 3 columns: Split(H, p1, Split(H, p2, p3))
        let mut tree = LayoutNode::leaf(p1, s1);
        tree.split_pane(p1, SplitDirection::Horizontal, p2, s2);
        tree.split_pane(p2, SplitDirection::Horizontal, p3, s3);

        // Before equalize: p1 = 0.5, p2 = 0.25, p3 = 0.25
        assert!((tree.pane_rect(p1).unwrap().width - 0.5).abs() < 1e-5);
        assert!((tree.pane_rect(p2).unwrap().width - 0.25).abs() < 1e-5);

        // Proportional equalize -> exact 1/3 each!
        tree.equalize();
        for p in [p1, p2, p3] {
            let w = tree.pane_rect(p).unwrap().width;
            assert!((w - (1.0 / 3.0)).abs() < 1e-4, "expected 1/3, got {w}");
        }

        // Resize p1 right by 0.1 -> grows p1
        let w1_before = tree.pane_rect(p1).unwrap().width;
        assert!(tree.resize_pane(p1, SpatialDirection::Right, 0.1));
        assert!(tree.pane_rect(p1).unwrap().width > w1_before + 0.05);

        // Resize p3 axis grow -> grows p3
        let w3_before = tree.pane_rect(p3).unwrap().width;
        assert!(tree.resize_pane_axis(p3, SplitDirection::Horizontal, 0.1));
        assert!(tree.pane_rect(p3).unwrap().width > w3_before);

        // Vertical resize on horizontal-only tree returns false cleanly
        assert!(!tree.resize_pane(p1, SpatialDirection::Down, 0.1));

        // Swap p1 and p3
        assert!(tree.swap_panes(p1, p3));
        assert_eq!(tree.pane_ids(), vec![p3, p2, p1]);
        assert_eq!(tree.session_for_pane(p1), Some(s1));
        assert_eq!(tree.session_for_pane(p3), Some(s3));
        assert!(!tree.swap_panes(p1, PaneId::new()));

        // Extract p2 for break-pane
        let missing = PaneId::new();
        let tree = tree.extract_pane(missing).unwrap_err();
        let (extracted, remaining) = tree.remove_and_extract(p2).unwrap();
        assert_eq!(
            extracted,
            ExtractedPane {
                pane_id: p2,
                session_id: s2
            }
        );
        let remaining = remaining.unwrap();
        assert_eq!(remaining.pane_ids(), vec![p3, p1]);
    }

    #[test]
    fn resize_with_path_and_equalize_with_changes_report_exact_mutations() {
        let p1 = PaneId::new();
        let p2 = PaneId::new();
        let p3 = PaneId::new();
        let mut tree = LayoutNode::leaf(p1, SessionId::new());
        tree.split_pane(p1, SplitDirection::Horizontal, p2, SessionId::new());
        tree.split_pane(p2, SplitDirection::Horizontal, p3, SessionId::new());

        let (path, next_ratio) = tree
            .resize_pane_with_path(p1, SpatialDirection::Right, 0.1)
            .expect("root split should resize");
        assert_eq!(path, Vec::<bool>::new());
        assert!((next_ratio - 0.6).abs() < 1e-5);

        let (axis_path, axis_ratio) = tree
            .resize_pane_axis_with_path(p3, SplitDirection::Horizontal, 0.1)
            .expect("nested split should resize");
        assert_eq!(axis_path, vec![true]);
        assert!((axis_ratio - 0.4).abs() < 1e-5);

        let changes = tree.equalize_with_changes();
        assert_eq!(changes.len(), 2);
        assert_eq!(changes[0].0, Vec::<bool>::new());
        assert!((changes[0].1 - (1.0 / 3.0)).abs() < 1e-5);
        assert_eq!(changes[1].0, vec![true]);
        assert!((changes[1].1 - 0.5).abs() < 1e-5);

        // Second equalize is a no-op with zero reported mutations.
        assert_eq!(tree.equalize_with_changes(), Vec::<(Vec<bool>, f32)>::new());
    }

    #[test]
    fn rotate_clockwise_and_counter_clockwise_cover_2_3_and_nested_trees_with_cycle_identity() {
        // Single-pane tree is a clean no-op.
        let p0 = PaneId::new();
        let s0 = SessionId::new();
        let mut single = LayoutNode::leaf(p0, s0);
        assert!(!single.rotate_clockwise());
        assert!(!single.rotate_counter_clockwise());
        assert_eq!(single.pane_ids(), vec![p0]);

        // 2-pane split: CW swaps [p1, p2] -> [p2, p1] -> [p1, p2] (2-cycle identity).
        let (p1, s1) = (PaneId::new(), SessionId::new());
        let (p2, s2) = (PaneId::new(), SessionId::new());
        let mut two = LayoutNode::leaf(p1, s1);
        two.split_pane(p1, SplitDirection::Horizontal, p2, s2);
        let two_initial = two.clone();
        assert!(two.rotate_clockwise());
        assert_eq!(two.pane_ids(), vec![p2, p1]);
        assert_eq!(two.session_for_pane(p1), Some(s1));
        assert_eq!(two.session_for_pane(p2), Some(s2));
        assert!(two.rotate_clockwise());
        assert_eq!(two, two_initial);
        assert!(two.rotate_counter_clockwise());
        assert_eq!(two.pane_ids(), vec![p2, p1]);
        assert!(two.rotate_clockwise());
        assert_eq!(two, two_initial);

        // 3-pane split: CW rotates right ([p1, p2, p3] -> [p3, p1, p2] -> [p2, p3, p1] -> [p1, p2, p3]).
        let (p3, s3) = (PaneId::new(), SessionId::new());
        let mut three = LayoutNode::leaf(p1, s1);
        three.split_pane(p1, SplitDirection::Horizontal, p2, s2);
        three.split_pane(p2, SplitDirection::Vertical, p3, s3);
        let three_initial = three.clone();
        assert!(three.rotate_clockwise());
        assert_eq!(three.pane_ids(), vec![p3, p1, p2]);
        assert!(three.rotate_clockwise());
        assert_eq!(three.pane_ids(), vec![p2, p3, p1]);
        assert!(three.rotate_clockwise());
        assert_eq!(three, three_initial);

        // Counter-clockwise is the exact inverse on 3 panes.
        assert!(three.rotate_counter_clockwise());
        assert_eq!(three.pane_ids(), vec![p2, p3, p1]);
        assert!(three.rotate_counter_clockwise());
        assert_eq!(three.pane_ids(), vec![p3, p1, p2]);
        assert!(three.rotate_counter_clockwise());
        assert_eq!(three, three_initial);

        // Nested 4-pane tree with custom ratios preserves exact geometry & full 4-cycle identity.
        let (p4, s4) = (PaneId::new(), SessionId::new());
        let mut nested = LayoutNode::leaf(p1, s1);
        nested.split_pane(p1, SplitDirection::Horizontal, p2, s2);
        nested.set_ratio_at_path(&[], 0.35);
        nested.split_pane(p1, SplitDirection::Vertical, p3, s3);
        nested.set_ratio_at_path(&[false], 0.65);
        nested.split_pane(p2, SplitDirection::Vertical, p4, s4);
        nested.set_ratio_at_path(&[true], 0.25);
        let nested_initial = nested.clone();
        let initial_order = nested.pane_ids();
        assert_eq!(initial_order, vec![p1, p3, p2, p4]);

        for _ in 0..4 {
            assert!(nested.rotate_clockwise());
        }
        assert_eq!(nested, nested_initial);

        assert!(nested.rotate_clockwise());
        assert_eq!(nested.pane_ids(), vec![p4, p1, p3, p2]);
        assert!(nested.rotate_counter_clockwise());
        assert_eq!(nested, nested_initial);
    }

    #[test]
    fn split_pane_with_subtree_covers_all_four_sides_multi_pane_and_missing_target() {
        let (p1, s1) = (PaneId::new(), SessionId::new());
        let (p2, s2) = (PaneId::new(), SessionId::new());
        let (p3, s3) = (PaneId::new(), SessionId::new());
        let missing = PaneId::new();

        // Missing target returns Err(inserted) without mutating tree.
        let mut tree = LayoutNode::leaf(p1, s1);
        let err = tree
            .split_pane_with_subtree(missing, SpatialDirection::Right, LayoutNode::leaf(p2, s2))
            .expect_err("missing target must return inserted subtree");
        assert_eq!(err, LayoutNode::leaf(p2, s2));
        assert_eq!(tree, LayoutNode::leaf(p1, s1));

        // Left places inserted as first in Horizontal split.
        let mut left_tree = LayoutNode::leaf(p1, s1);
        left_tree
            .split_pane_with_subtree(p1, SpatialDirection::Left, LayoutNode::leaf(p2, s2))
            .expect("left split should succeed");
        assert_eq!(left_tree.pane_ids(), vec![p2, p1]);
        let lb = left_tree.compute_bounds();
        assert!(lb[0].rect.x < lb[1].rect.x);

        // Right places inserted as second in Horizontal split.
        let mut right_tree = LayoutNode::leaf(p1, s1);
        right_tree
            .split_pane_with_subtree(p1, SpatialDirection::Right, LayoutNode::leaf(p2, s2))
            .expect("right split should succeed");
        assert_eq!(right_tree.pane_ids(), vec![p1, p2]);
        let rb = right_tree.compute_bounds();
        assert!(rb[0].rect.x < rb[1].rect.x);

        // Up places inserted as first in Vertical split.
        let mut up_tree = LayoutNode::leaf(p1, s1);
        up_tree
            .split_pane_with_subtree(p1, SpatialDirection::Up, LayoutNode::leaf(p2, s2))
            .expect("up split should succeed");
        assert_eq!(up_tree.pane_ids(), vec![p2, p1]);
        let ub = up_tree.compute_bounds();
        assert!(ub[0].rect.y < ub[1].rect.y);

        // Down places a multi-pane subtree as second in Vertical split, preserving all leaves.
        let mut sub = LayoutNode::leaf(p2, s2);
        assert!(sub.split_pane(p2, SplitDirection::Horizontal, p3, s3));
        let mut down_tree = LayoutNode::leaf(p1, s1);
        down_tree
            .split_pane_with_subtree(p1, SpatialDirection::Down, sub)
            .expect("down subtree split should succeed");
        assert_eq!(down_tree.pane_ids(), vec![p1, p2, p3]);
        assert_eq!(down_tree.session_for_pane(p1), Some(s1));
        assert_eq!(down_tree.session_for_pane(p2), Some(s2));
        assert_eq!(down_tree.session_for_pane(p3), Some(s3));
        let db = down_tree.compute_bounds();
        assert!(db[0].rect.y < db[1].rect.y);
        assert!(db[0].rect.y < db[2].rect.y);
        assert!(db[1].rect.x < db[2].rect.x);
    }
}
