//! GUI vector card for the GROUPS window (milestone AV, AV0): one stacked status bar per session,
//! built from the same [`Rollup`] counts the TUI badges show.

use ratatui::layout::Rect;

use crate::ui::pixel_canvas::PixelCanvasBuffer;
use crate::ui::renderer::GuiImageTexture;
use crate::wm::WindowManager;
use crate::wm::group_view::model::Rollup;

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

/// Renders the window backdrop plus a rollup bar per session.
pub fn draw_group_view_vector(wm: &WindowManager, rect: Rect, cell_w: u16, cell_h: u16) -> Option<GuiImageTexture> {
    if rect.width == 0 || rect.height == 0 || cell_w == 0 || cell_h == 0 {
        return None;
    }
    let px_w = u32::from(rect.width) * u32::from(cell_w);
    let px_h = u32::from(rect.height) * u32::from(cell_h);
    let mut canvas = PixelCanvasBuffer::new(px_w, px_h, [0x14, 0x18, 0x24, 0xf2]);
    canvas.draw_rect_aa(0.0, 0.0, px_w as f32, px_h as f32, false, (0x4a, 0x55, 0x68), 1.0);
    let bar_h = u32::from(cell_h).max(2);
    let inner_w = px_w.saturating_sub(8);
    for (i, s) in wm.group_view_sessions().iter().enumerate() {
        let y = 4 + i as u32 * (bar_h + 2);
        if y + bar_h + 4 > px_h {
            break;
        }
        let mut x = 4u32;
        for (seg, color) in bar_segments(&s.rollup, inner_w).into_iter().zip(COLORS) {
            if seg > 0 {
                canvas.draw_rect_aa(x as f32, y as f32, seg as f32, bar_h as f32, true, color, 1.0);
                x += seg;
            }
        }
    }
    Some(GuiImageTexture {
        id: GROUP_VIEW_TEXTURE_ID,
        x_px: 0,
        y_px: 0,
        width_px: px_w,
        height_px: px_h,
        pixel_width: cell_w,
        pixel_height: cell_h,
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
