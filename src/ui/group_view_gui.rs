//! GUI vector layer for the GROUPS window (milestone AV, AV0): one thin rollup bar per session row,
//! aligned with that row of the TUI tree and built from the same [`Rollup`] counts the badges show.

use ratatui::layout::Rect;

use crate::ui::pixel_canvas::PixelCanvasBuffer;
use crate::ui::renderer::GuiImageTexture;
use crate::wm::WindowManager;
use crate::wm::group_view::geometry::group_view_layout;
use crate::wm::group_view::model::{Rollup, RowKind};

/// Dedicated texture id for the GROUPS GUI card.
pub const GROUP_VIEW_TEXTURE_ID: u32 = 990_001;

/// Segment widths `(errored, blocked, done, working, idle)` in `0..=total_px`, in badge order.
pub fn bar_segments(r: &Rollup, total_px: u32) -> [u32; 5] {
    let n = (r.errored + r.blocked + r.done + r.working + r.idle) as u64;
    if n == 0 {
        return [0; 5];
    }
    let part = |c: usize| (c as u64 * u64::from(total_px) / n) as u32;
    [part(r.errored), part(r.blocked), part(r.done), part(r.working), part(r.idle)]
}

const COLORS: [(u8, u8, u8); 5] =
    [(0xe0, 0x5a, 0x5a), (0xe0, 0xb0, 0x4a), (0x7a, 0x9c, 0xe0), (0x5f, 0xb3, 0x8f), (0x7a, 0x84, 0x96)];

/// Pixel height of the rollup bar at the bottom of a session row cell.
pub fn bar_height_px(cell_h: u16) -> u32 {
    (u32::from(cell_h) / 6).clamp(2, 4)
}

/// One session row's bar rectangle `(x, y, w)` in texture pixels (`y` is the bar's top), for the
/// tree column `tree` and the row at `row_in_view` (0 = first visible row). The bar sits in the
/// bottom pixels of the row's cell, inset one cell on each side, so the row text stays readable.
pub fn row_bar_px(tree_w: u16, row_in_view: u16, cell_w: u16, cell_h: u16) -> (u32, u32, u32) {
    let x = u32::from(cell_w);
    let w = u32::from(tree_w.saturating_sub(2)) * u32::from(cell_w);
    let y = (u32::from(row_in_view) + 1) * u32::from(cell_h) - bar_height_px(cell_h);
    (x, y, w)
}

/// A transparent texture over the tree column holding one rollup bar per visible session row,
/// aligned with that row (rows come from [`GroupViewLayout::visible_rows`], the geometry the TUI
/// renderer uses). The window frame, text and selection stay cell content. `None` when the window
/// is hidden, too small to be drawn, or outside `viewport`.
pub fn draw_group_view_vector(wm: &WindowManager, ws: Rect, viewport: Rect, cell_w: u16, cell_h: u16) -> Option<GuiImageTexture> {
    let lay = group_view_layout(wm, ws)?;
    let tree = lay.tree;
    if cell_w == 0 || cell_h == 0 || tree.width < 3 || tree.height == 0 || lay.outer.intersection(viewport) != lay.outer {
        return None;
    }
    let px_w = u32::from(tree.width) * u32::from(cell_w);
    let px_h = u32::from(tree.height) * u32::from(cell_h);
    if u64::from(px_w) * u64::from(px_h) > 16 * 1024 * 1024 || px_w > u32::from(u16::MAX) || px_h > u32::from(u16::MAX) {
        return None;
    }
    let model = wm.group_view_model();
    let bar_h = bar_height_px(cell_h) as f32;
    let mut canvas = PixelCanvasBuffer::new(px_w, px_h, [0, 0, 0, 0]);
    let mut any = false;
    for (idx, y) in lay.visible_rows(wm.group_view().scroll, model.rows.len()) {
        let r = &model.rows[idx];
        if !matches!(r.kind, RowKind::Session { .. }) {
            continue;
        }
        let (x, by, w) = row_bar_px(tree.width, y - tree.y, cell_w, cell_h);
        let segs = bar_segments(&r.rollup, w);
        if segs.iter().all(|s| *s == 0) {
            continue;
        }
        any = true;
        canvas.draw_rect_aa(x as f32, by as f32, w as f32, bar_h, true, (0x2a, 0x30, 0x3c), 1.0);
        let mut sx = x;
        for (seg, color) in segs.into_iter().zip(COLORS) {
            if seg > 0 {
                canvas.draw_rect_aa(sx as f32, by as f32, seg as f32, bar_h, true, color, 1.0);
                sx += seg;
            }
        }
    }
    if !any {
        return None;
    }
    Some(GuiImageTexture {
        id: GROUP_VIEW_TEXTURE_ID,
        x_px: u32::from(tree.x.saturating_sub(viewport.x)) * u32::from(cell_w),
        y_px: u32::from(tree.y.saturating_sub(viewport.y)) * u32::from(cell_h),
        width_px: px_w,
        height_px: px_h,
        pixel_width: px_w as u16,
        pixel_height: px_h as u16,
        rgba_bytes: canvas.rgba,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segments_scale_to_width() {
        let r = Rollup { errored: 1, blocked: 1, done: 0, working: 2, idle: 0, untracked: 3 };
        assert_eq!(bar_segments(&r, 100), [25, 25, 0, 50, 0]);
        assert_eq!(bar_segments(&Rollup::default(), 100), [0; 5]);
    }
}
