//! GROUPS window geometry: the single source of rect, layout and hit-testing used by both the
//! renderers and the mouse planner (AV0). Pure; no `WindowManager` state is read here except in
//! the two thin wrappers at the bottom.

use ratatui::layout::Rect;

use crate::wm::{WindowManager, WindowResizeEdge};

/// Title-bar badge targets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroupBadge {
    Pin,
    Dock,
    Close,
}

/// Smallest outer size the window is drawn (and hit-tested) at; below it nothing is drawn, so
/// nothing may swallow clicks either.
pub const MIN_RENDER_W: u16 = 24;
pub const MIN_RENDER_H: u16 = 7;
/// Inner width from which the detail pane is shown beside the tree.
pub const DETAIL_MIN_INNER_W: u16 = 62;

/// Mouse hit-test regions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroupHit {
    Outside,
    Title,
    Badge(GroupBadge),
    Edge(WindowResizeEdge),
    /// The expand/collapse marker of a session row (absolute row index).
    Marker(usize),
    /// A tree row (absolute row index).
    Row(usize),
    Detail,
    Footer,
    Body,
}

/// Rows that fit in a window of outer height `h` (frame 2 + summary line + footer line).
pub fn rows_capacity(h: u16) -> u16 {
    h.saturating_sub(4).max(1)
}

/// Resolved layout of one window (absolute cells).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupViewLayout {
    pub outer: Rect,
    pub inner: Rect,
    pub header_y: u16,
    pub rows_y: u16,
    pub rows_h: u16,
    pub footer_y: u16,
    /// Tree column (rows area, full height of `rows_h`).
    pub tree: Rect,
    /// Detail pane, when the window is wide enough.
    pub detail: Option<Rect>,
    pub badges: Vec<(GroupBadge, u16)>,
}

impl GroupViewLayout {
    pub fn compute(outer: Rect) -> Self {
        let inner = Rect::new(outer.x + 1, outer.y + 1, outer.width.saturating_sub(2), outer.height.saturating_sub(2));
        let rows_h = rows_capacity(outer.height);
        let rows_y = inner.y + 1;
        let (tree, detail) = if inner.width >= DETAIL_MIN_INNER_W {
            let tw = inner.width * 55 / 100;
            let tree = Rect::new(inner.x, rows_y, tw, rows_h);
            // One divider column between the panes.
            let detail = Rect::new(inner.x + tw + 1, rows_y, inner.width - tw - 1, rows_h);
            (tree, Some(detail))
        } else {
            (Rect::new(inner.x, rows_y, inner.width, rows_h), None)
        };
        // Aligned with the three 3-cell `[_][□][X]` controls the Borland frame draws.
        let badges = vec![
            (GroupBadge::Pin, outer.x + outer.width.saturating_sub(11)),
            (GroupBadge::Dock, outer.x + outer.width.saturating_sub(8)),
            (GroupBadge::Close, outer.x + outer.width.saturating_sub(5)),
        ];
        Self { outer, inner, header_y: inner.y, rows_y, rows_h, footer_y: rows_y + rows_h, tree, detail, badges }
    }

    /// The tree rows drawn for a list of `total` rows scrolled to `scroll`: `(row index, absolute y)`.
    /// The one place the row geometry lives; the TUI renderer and the GUI vector layer both use it.
    pub fn visible_rows(&self, scroll: usize, total: usize) -> impl Iterator<Item = (usize, u16)> + use<> {
        let (y0, h) = (self.tree.y, usize::from(self.rows_h));
        (0..h).map(move |i| (scroll + i, y0 + i as u16)).take_while(move |(idx, _)| *idx < total)
    }

    /// Pure classification of a cell. `rows` are the visible rows' `(is_session)` flags, `scroll`
    /// the first displayed row.
    pub fn hit(&self, col: u16, row: u16, rows: &[bool], scroll: usize) -> GroupHit {
        let o = self.outer;
        if col < o.x || col >= o.x + o.width || row < o.y || row >= o.y + o.height {
            return GroupHit::Outside;
        }
        let (l, r) = (col == o.x, col + 1 == o.x + o.width);
        let (t, b) = (row == o.y, row + 1 == o.y + o.height);
        use WindowResizeEdge as E;
        if t {
            if l {
                return GroupHit::Edge(E::TopLeft);
            }
            if r {
                return GroupHit::Edge(E::TopRight);
            }
            if o.width >= 20 {
                for (bd, x) in &self.badges {
                    if col >= *x && col < *x + 3 {
                        return GroupHit::Badge(*bd);
                    }
                }
            }
            return GroupHit::Title;
        }
        if b {
            return GroupHit::Edge(if l {
                E::BottomLeft
            } else if r {
                E::BottomRight
            } else {
                E::Bottom
            });
        }
        if l {
            return GroupHit::Edge(E::Left);
        }
        if r {
            return GroupHit::Edge(E::Right);
        }
        let inside = |rc: Rect| col >= rc.x && col < rc.x + rc.width && row >= rc.y && row < rc.y + rc.height;
        if inside(self.tree) {
            let idx = scroll + usize::from(row - self.tree.y);
            if let Some(is_session) = rows.get(idx) {
                if *is_session && col < self.tree.x + 2 {
                    return GroupHit::Marker(idx);
                }
                return GroupHit::Row(idx);
            }
            return GroupHit::Body;
        }
        if self.detail.is_some_and(inside) {
            return GroupHit::Detail;
        }
        if row == self.footer_y {
            return GroupHit::Footer;
        }
        GroupHit::Body
    }
}

/// Layout of the open window inside `ws`.
pub fn group_view_layout(wm: &WindowManager, ws: Rect) -> Option<GroupViewLayout> {
    wm.group_view_rect(ws)
        .filter(|r| r.width >= MIN_RENDER_W && r.height >= MIN_RENDER_H)
        .map(GroupViewLayout::compute)
}

impl WindowManager {
    /// Hit-test shortcut mirroring `traffic_monitor_hit`.
    pub fn group_view_hit(&self, ws: Rect, col: u16, row: u16) -> GroupHit {
        match group_view_layout(self, ws) {
            Some(l) => {
                let flags: Vec<bool> = self
                    .group_view_model()
                    .rows
                    .iter()
                    .map(|r| matches!(r.kind, super::model::RowKind::Session { .. }))
                    .collect();
                l.hit(col, row, &flags, self.group_view.scroll)
            }
            None => GroupHit::Outside,
        }
    }

    /// Rows that fit in the window as it is drawn now.
    pub fn group_view_visible_rows(&self) -> usize {
        let ws = self.dock_base_area();
        self.group_view_rect(ws).map_or(8, |r| rows_capacity(r.height) as usize).max(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_and_hits() {
        let lay = GroupViewLayout::compute(Rect::new(2, 1, 80, 20));
        assert_eq!(lay.rows_h, 16);
        assert!(lay.detail.is_some());
        let flags = [true, false, false, true];
        let (x, y) = (lay.tree.x, lay.tree.y);
        assert_eq!(lay.hit(x, y, &flags, 0), GroupHit::Marker(0));
        assert_eq!(lay.hit(x + 5, y + 1, &flags, 0), GroupHit::Row(1));
        assert_eq!(lay.hit(x + 5, y + 3, &flags, 0), GroupHit::Row(3));
        assert_eq!(lay.hit(x + 5, y + 3, &flags, 2), GroupHit::Body);
        assert_eq!(lay.hit(x + 5, y + 9, &flags, 0), GroupHit::Body);
        assert_eq!(lay.hit(0, 0, &flags, 0), GroupHit::Outside);
        assert_eq!(lay.hit(10, 1, &flags, 0), GroupHit::Title);
        assert_eq!(lay.hit(lay.badges[2].1, 1, &flags, 0), GroupHit::Badge(GroupBadge::Close));
        let d = lay.detail.unwrap();
        assert_eq!(lay.hit(d.x + 1, d.y, &flags, 0), GroupHit::Detail);
    }

    #[test]
    fn narrow_window_has_no_detail() {
        let lay = GroupViewLayout::compute(Rect::new(0, 0, 50, 12));
        assert!(lay.detail.is_none());
        assert_eq!(lay.tree.width, lay.inner.width);
    }
}
