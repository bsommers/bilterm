//! Where a tiled window sat in the BSP tree (`LeafSlot`) and how to put it back (`TR1`).
//!
//! Minimizing removes the leaf from the [`SplitTree`] (the sibling subtree is promoted). The slot
//! records the path to the promoted node, the split direction, ratio and side, plus the first leaf
//! of the sibling subtree as an anchor. Restore re-wraps the node at that path when the anchor still
//! heads it (an untouched tree comes back identical); otherwise it falls back to splitting the anchor
//! leaf with the same direction/side/ratio, then to splitting the focused window vertically.

use serde::{Deserialize, Serialize};

use crate::pane::PaneId;
use crate::wm::split_tree::{SplitDirection, SplitNode, SplitTree};

/// Position of a removed leaf in the tree.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeafSlot {
    /// Path to the node that replaced the leaf's parent split (`false` = first child).
    pub path: Vec<bool>,
    pub direction: SplitDirection,
    pub ratio_pct: u16,
    /// The leaf was the `first` child of its parent split.
    pub leaf_first: bool,
    /// First leaf of the sibling subtree.
    pub anchor: PaneId,
}

fn first_leaf(node: &SplitNode) -> PaneId {
    match node {
        SplitNode::Leaf(id) => *id,
        SplitNode::Split { first, .. } => first_leaf(first),
    }
}

fn find(node: &SplitNode, id: PaneId, path: &mut Vec<bool>) -> Option<LeafSlot> {
    let SplitNode::Split { direction, ratio_pct, first, second } = node else {
        return None;
    };
    let slot = |leaf_first: bool, sib: &SplitNode| LeafSlot {
        path: path.clone(),
        direction: *direction,
        ratio_pct: *ratio_pct,
        leaf_first,
        anchor: first_leaf(sib),
    };
    if matches!(**first, SplitNode::Leaf(i) if i == id) {
        return Some(slot(true, second));
    }
    if matches!(**second, SplitNode::Leaf(i) if i == id) {
        return Some(slot(false, first));
    }
    for (side, child) in [(false, first), (true, second)] {
        path.push(side);
        if let Some(s) = find(child, id, path) {
            return Some(s);
        }
        path.pop();
    }
    None
}

/// The slot of leaf `id`; `None` for the sole root leaf or an absent pane.
pub fn slot_of(tree: &SplitTree, id: PaneId) -> Option<LeafSlot> {
    find(tree.root(), id, &mut Vec::new())
}

fn insert_at_slot(tree: &mut SplitTree, id: PaneId, slot: &LeafSlot) -> bool {
    let mut node = tree.root_mut();
    for &side in &slot.path {
        node = match node {
            SplitNode::Split { first, second, .. } => {
                if side { &mut **second } else { &mut **first }
            }
            SplitNode::Leaf(_) => return false,
        };
    }
    if first_leaf(node) != slot.anchor {
        return false;
    }
    let existing = std::mem::replace(node, SplitNode::Leaf(id));
    let (first, second) = if slot.leaf_first {
        (SplitNode::Leaf(id), existing)
    } else {
        (existing, SplitNode::Leaf(id))
    };
    *node = SplitNode::Split {
        direction: slot.direction,
        ratio_pct: slot.ratio_pct,
        first: Box::new(first),
        second: Box::new(second),
    };
    true
}

fn set_parent_ratio(node: &mut SplitNode, id: PaneId, pct: u16) -> bool {
    let SplitNode::Split { ratio_pct, first, second, .. } = node else {
        return false;
    };
    if matches!(**first, SplitNode::Leaf(i) if i == id) || matches!(**second, SplitNode::Leaf(i) if i == id) {
        *ratio_pct = pct;
        return true;
    }
    set_parent_ratio(first, id, pct) || set_parent_ratio(second, id, pct)
}

/// Puts leaf `id` back. `focus` is the window to split when the slot cannot be honoured.
pub fn restore_leaf(tree: &mut SplitTree, id: PaneId, slot: Option<&LeafSlot>, focus: Option<PaneId>) {
    if tree.contains(id) {
        return;
    }
    if let Some(slot) = slot {
        if insert_at_slot(tree, id, slot) {
            return;
        }
        if tree.contains(slot.anchor) && tree.split_leaf(slot.anchor, id, slot.direction) {
            if slot.leaf_first {
                tree.swap_leaves(id, slot.anchor);
            }
            set_parent_ratio(tree.root_mut(), id, slot.ratio_pct);
            return;
        }
    }
    let target = focus.filter(|f| tree.contains(*f)).or_else(|| tree.leaves().first().copied());
    match target {
        Some(t) => {
            tree.split_leaf(t, id, SplitDirection::Vertical);
        }
        None => *tree = SplitTree::new(id),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Deterministic xorshift so the "property" test needs no extra crate.
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
    }

    fn random_tree(rng: &mut Rng, n: usize) -> SplitTree {
        let mut t = SplitTree::new(1);
        for id in 2..=n {
            let leaves = t.leaves();
            let target = leaves[(rng.next() as usize) % leaves.len()];
            let dir = if rng.next().is_multiple_of(2) { SplitDirection::Vertical } else { SplitDirection::Horizontal };
            t.split_leaf(target, id, dir);
            let pct = 10 + (rng.next() % 81) as u16;
            set_parent_ratio(t.root_mut(), id, pct);
        }
        t
    }

    #[test]
    fn minimize_then_restore_is_identical_for_random_layouts() {
        let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
        for n in 1..=6 {
            for _ in 0..40 {
                let original = random_tree(&mut rng, n);
                for id in 1..=n {
                    let mut t = original.clone();
                    let slot = slot_of(&t, id);
                    let removed = t.remove_leaf(id);
                    assert_eq!(removed, n > 1);
                    if removed {
                        restore_leaf(&mut t, id, slot.as_ref(), None);
                    }
                    assert_eq!(t, original, "n={n} id={id}");
                }
            }
        }
    }

    #[test]
    fn lifo_minimize_all_but_one_then_restore_is_identical() {
        let mut rng = Rng(0xdead_beef_cafe_f00d);
        for n in 2..=6 {
            for _ in 0..40 {
                let original = random_tree(&mut rng, n);
                let mut t = original.clone();
                let mut stack = Vec::new();
                let mut ids: Vec<PaneId> = (1..=n).collect();
                while ids.len() > 1 {
                    let id = ids.remove((rng.next() as usize) % ids.len());
                    let slot = slot_of(&t, id);
                    assert!(t.remove_leaf(id));
                    stack.push((id, slot));
                }
                while let Some((id, slot)) = stack.pop() {
                    restore_leaf(&mut t, id, slot.as_ref(), None);
                }
                assert_eq!(t, original, "n={n}");
            }
        }
    }

    #[test]
    fn changed_tree_falls_back_without_losing_the_window() {
        let mut t = SplitTree::new(1);
        t.split_leaf(1, 2, SplitDirection::Vertical);
        t.split_leaf(2, 3, SplitDirection::Horizontal);
        let slot = slot_of(&t, 3);
        t.remove_leaf(3);
        // The anchor (2) is gone: restore splits the focused window instead.
        t.remove_leaf(2);
        restore_leaf(&mut t, 3, slot.as_ref(), Some(1));
        assert!(t.contains(3) && t.contains(1) && t.leaves().len() == 2);
    }
}
