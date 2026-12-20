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

    /// Removes `target` from the tree, collapsing its parent split if needed.
    ///
    /// Returns:
    /// - `None` if `target` was not found in the tree (tree unchanged),
    /// - `Some(None)` if `target` was the only pane (root leaf removed),
    /// - `Some(Some(new_root))` with the updated tree after removal.
    #[allow(clippy::option_option)] // Tri-state: not found / root removed / updated tree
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
            LayoutNode::Split { ratio, .. } => assert_eq!(ratio, LayoutNode::MAX_RATIO),
            LayoutNode::Leaf { .. } => panic!("expected split"),
        }
    }
}
