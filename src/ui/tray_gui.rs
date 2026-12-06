//! GUI vector chips for the minimize tray strip (`TR1`). The cell strip of [`super::tray_ui`] is
//! always painted (the GUI draws the same buffer); this adds a sharper vector layer in scaled cells
//! from the same [`TrayLayout`](crate::wm::tray::geometry::TrayLayout), the pattern of
//! `traffic_monitor_gui.rs`.

use ratatui::layout::Rect;

use crate::ui::pixel_canvas::PixelCanvasBuffer;
use crate::ui::renderer::{GuiImageTexture, ratatui_color_to_rgba};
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

/// Blends `rgb` towards `toward` by `pct` percent.
fn mix(rgb: [u8; 4], toward: [u8; 4], pct: u32) -> (u8, u8, u8) {
    let m = |a: u8, b: u8| ((u32::from(a) * (100 - pct) + u32::from(b) * pct) / 100) as u8;
    (m(rgb[0], toward[0]), m(rgb[1], toward[1]), m(rgb[2], toward[2]))
}

/// The strip backdrop with one chip per item. A texture is a backdrop (the cell text, `TRAY`
/// label and `[n title]` chips, is drawn over it), so chip fills are the frame colour tinted a
/// little towards the accent and the focused cursor chip gets a stronger tint plus an outline.
/// `viewport` is the rect the frame's pixel origin refers to (the strip's pixel position is
/// relative to it).
pub fn draw_tray_vector(wm: &WindowManager, ws: Rect, viewport: Rect, cell_w: u16, cell_h: u16) -> Option<GuiImageTexture> {
    let layout = wm.tray_layout(ws)?;
    if cell_w == 0 || cell_h == 0 || layout.strip.width == 0 || layout.strip.height == 0 {
        return None;
    }
    let px_w = u32::from(layout.strip.width) * u32::from(cell_w);
    let px_h = u32::from(layout.strip.height) * u32::from(cell_h);
    let palette = wm.config().palette();
    let frame = ratatui_color_to_rgba(palette.window_frame_bg, [0, 0, 0x84, 255]);
    let accent = ratatui_color_to_rgba(palette.active_border_fg, [0x6f, 0xc3, 0xe8, 255]);
    let mut canvas = PixelCanvasBuffer::new(px_w, px_h, [frame[0], frame[1], frame[2], 255]);
    let cursor = wm.tray().cursor;
    let focused = wm.tray().focused;
    for (item, [x, y, w, h]) in chip_rects_px(wm, ws, cell_w, cell_h) {
        let selected = focused && item == cursor;
        let fill = mix(frame, accent, if selected { 30 } else { 12 });
        canvas.draw_rect_aa(x as f32, y as f32, w as f32, h as f32, true, fill, 1.0);
        let edge = mix(frame, accent, if selected { 100 } else { 40 });
        canvas.draw_rect_aa(x as f32, y as f32, w as f32 - 1.0, h as f32 - 1.0, false, edge, 1.0);
    }
    Some(GuiImageTexture {
        id: TRAY_TEXTURE_ID,
        x_px: u32::from(layout.strip.x.saturating_sub(viewport.x)) * u32::from(cell_w),
        y_px: u32::from(layout.strip.y.saturating_sub(viewport.y)) * u32::from(cell_h),
        width_px: px_w,
        height_px: px_h,
        pixel_width: px_w as u16,
        pixel_height: px_h as u16,
        rgba_bytes: canvas.rgba,
    })
}
