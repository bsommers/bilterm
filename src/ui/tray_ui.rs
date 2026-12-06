//! TUI renderer of the minimize tray strip (`TR1`). Draws only from [`TrayLayout`]; never
//! computes its own rect. Titles are sanitised by the layout; the leading agent / program badge
//! glyph is one cell wide (ASCII under the ASCII and CP437 glyph packs).

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};

use crate::config::BiltermConfig;
use crate::ui::drawer::highlight::{RowMark, mark_style};
use crate::ui::glyphs::GlyphSet;
use crate::ui::theme::ThemePalette;
use crate::wm::WindowManager;

fn put(buf: &mut Buffer, bounds: Rect, x: u16, text: &str, style: Style) {
    let mut cx = x;
    for ch in text.chars() {
        if cx >= bounds.x + bounds.width {
            break;
        }
        if let Some(cell) = buf.cell_mut((cx, bounds.y)) {
            cell.set_symbol(ch.encode_utf8(&mut [0; 4]));
            cell.set_style(style);
        }
        cx += 1;
    }
}

/// Draws the strip for the real workspace area `ws` (nothing when no strip is shown).
pub fn render_tray(wm: &WindowManager, ws: Rect, cfg: &BiltermConfig, palette: &ThemePalette, _glyphs: &GlyphSet, buf: &mut Buffer) {
    let Some(layout) = wm.tray_layout(ws) else { return };
    let base = Style::default().fg(palette.title_fg).bg(palette.window_frame_bg);
    for x in layout.strip.x..layout.strip.x + layout.strip.width {
        if let Some(cell) = buf.cell_mut((x, layout.strip.y)) {
            cell.set_symbol(" ");
            cell.set_style(base);
        }
    }
    let focused = wm.tray().focused;
    let label_style = if focused {
        base.fg(palette.active_border_fg).add_modifier(Modifier::BOLD | Modifier::REVERSED)
    } else {
        base.fg(palette.active_border_fg).add_modifier(Modifier::BOLD)
    };
    put(buf, layout.strip, layout.label.x, "TRAY", label_style);
    let modern = cfg.is_modern() || palette.is_modern_look();
    let cursor = wm.tray().cursor;
    for chip in &layout.chips {
        let mark = if focused && chip.item == cursor { RowMark::Selected } else { RowMark::Plain };
        let style = mark_style(base, palette, modern, mark);
        let bounds = Rect::new(chip.rect.x, chip.rect.y, chip.rect.width, 1);
        put(buf, bounds, chip.rect.x, &chip.text, style);
    }
    let marker = base.fg(palette.active_border_fg).add_modifier(Modifier::BOLD);
    if let Some(l) = layout.left {
        put(buf, layout.strip, l.x, "<", marker);
    }
    if let Some(r) = layout.right {
        put(buf, layout.strip, r.x, ">", marker);
    }
}
