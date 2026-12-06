//! GUI vector chips for the minimize tray strip (`TR1`). The cell strip of [`super::tray_ui`] is
//! always painted (the GUI draws the same buffer); this adds a sharper vector layer in scaled cells
//! from the same [`TrayLayout`](crate::wm::tray::geometry::TrayLayout), the pattern of
//! `traffic_monitor_gui.rs`.

use ratatui::layout::Rect;

use crate::ui::pixel_canvas::PixelCanvasBuffer;
use crate::ui::renderer::GuiImageTexture;
use crate::wm::WindowManager;

/// Dedicated texture id for the tray strip card.
pub const TRAY_TEXTURE_ID: u32 = 991_000;

/// Chip rectangles in pixels (`x, y, w, h` relative to the strip), one per laid-out chip.
pub fn chip_rects_px(wm: &WindowManager, ws: Rect, cell_w: u16, cell_h: u16) -> Vec<(usize, [u32; 4])> {
    let Some(l) = wm.tray_layout(ws) else { return Vec::new() };
    l.chips
        .iter()
        .map(|c| {
            let x = u32::from(c.rect.x - l.strip.x) * u32::from(cell_w);
            let w = u32::from(c.rect.width) * u32::from(cell_w);
            (c.item, [x, 2, w, u32::from(cell_h).saturating_sub(4)])
        })
        .collect()
}

/// The strip backdrop with one outlined chip per item; the focused cursor chip is filled.
pub fn draw_tray_vector(wm: &WindowManager, ws: Rect, cell_w: u16, cell_h: u16) -> Option<GuiImageTexture> {
    let layout = wm.tray_layout(ws)?;
    if cell_w == 0 || cell_h == 0 {
        return None;
    }
    let px_w = u32::from(layout.strip.width) * u32::from(cell_w);
    let px_h = u32::from(cell_h);
    let mut canvas = PixelCanvasBuffer::new(px_w, px_h, [0x14, 0x18, 0x24, 0xf2]);
    let cursor = wm.tray().cursor;
    let focused = wm.tray().focused;
    for (item, [x, y, w, h]) in chip_rects_px(wm, ws, cell_w, cell_h) {
        let selected = focused && item == cursor;
        let color = if selected { (0x6f, 0xc3, 0xe8) } else { (0x4a, 0x55, 0x68) };
        canvas.draw_rect_aa(x as f32, y as f32, w as f32, h as f32, selected, color, 1.0);
    }
    Some(GuiImageTexture {
        id: TRAY_TEXTURE_ID,
        x_px: u32::from(layout.strip.x) * u32::from(cell_w),
        y_px: u32::from(layout.strip.y) * u32::from(cell_h),
        width_px: px_w,
        height_px: px_h,
        pixel_width: cell_w,
        pixel_height: cell_h,
        rgba_bytes: canvas.rgba,
    })
}
