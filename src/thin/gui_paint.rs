//! GUI thin-client paint prep (PR 11 spike, `docs/plans/gui-thin-client-spike.md`): turns the
//! host's composed cell stream ([`Screen`]) plus the `Surfaces` pixel sideband into the same
//! [`GuiFrameSurface`] (quads, glyph runs, image textures) the in-process GUI hands to its X11 /
//! GDI / CoreText canvases. Pure and window-free, so it is tested headlessly; option A of the
//! thin-client plan (cell-only fidelity + pixel surfaces).

use std::collections::BTreeMap;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Modifier;

use super::screen::Screen;
use crate::attach::client::ui::paint;
use crate::attach::sideband::{validate_surfaces, SurfaceItem};
use crate::ui::renderer::{ratatui_color_to_rgba, GuiFrameSurface, GuiGlyphRun, GuiImageTexture, GuiQuadPrimitive};
use crate::vt::snapshot::GridSnapshot;

/// Colours for cells the host left at the terminal default (`Color::Reset`); the in-process GUI
/// uses the same two palette slots.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GuiDefaults {
    pub fg: [u8; 4],
    pub bg: [u8; 4],
}

impl GuiDefaults {
    pub fn from_config(cfg: &crate::config::BiltermConfig) -> Self {
        let pal = cfg.palette();
        Self { fg: ratatui_color_to_rgba(pal.title_fg, [255, 255, 255, 255]), bg: ratatui_color_to_rgba(pal.window_frame_bg, [0, 0, 0x84, 255]) }
    }
}

impl Default for GuiDefaults {
    fn default() -> Self {
        Self { fg: [255, 255, 255, 255], bg: [0, 0, 0x84, 255] }
    }
}

struct Pixels {
    rev: u64,
    w: u16,
    h: u16,
    rgba: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Placement {
    id: u32,
    rect: (u16, u16, u16, u16),
}

/// Client-side copy of the host's pixel surfaces, drawn as GPU textures instead of Kitty escapes.
/// Same rules as the TUI [`super::surfaces::SurfaceView`]: a malformed frame is refused whole,
/// only listed ids stay cached (bounded by the per-frame caps).
#[derive(Default)]
pub struct GuiSurfaces {
    cache: BTreeMap<u32, Pixels>,
    placed: Vec<Placement>,
}

impl GuiSurfaces {
    pub fn apply(&mut self, screen_cols: u16, screen_rows: u16, items: &[SurfaceItem]) -> Result<(), String> {
        validate_surfaces(screen_cols, screen_rows, items).map_err(|e| e.to_string())?;
        let mut decoded = Vec::new();
        for it in items {
            if let Some(rgba) = it.decode_rgba().map_err(|e| e.to_string())? {
                decoded.push((it.id, Pixels { rev: it.rev, w: it.px_w, h: it.px_h, rgba }));
            }
        }
        self.cache.extend(decoded);
        let placed: Vec<Placement> = items
            .iter()
            .filter(|it| self.cache.get(&it.id).is_some_and(|p| p.rev == it.rev && (p.w, p.h) == (it.px_w, it.px_h)))
            .map(|it| Placement { id: it.id, rect: (it.col, it.row, it.cols, it.rows) })
            .collect();
        self.cache.retain(|id, _| placed.iter().any(|p| p.id == *id));
        self.placed = placed;
        Ok(())
    }

    pub fn len(&self) -> usize {
        self.placed.len()
    }

    pub fn is_empty(&self) -> bool {
        self.placed.is_empty()
    }

    /// Pushes one texture per placement at its cell rect scaled to `(cw, ch)` pixels per cell.
    /// The pixels are cloned per frame (the canvas API owns its textures); see the spike report.
    pub fn push_textures(&self, cw: u16, ch: u16, out: &mut Vec<GuiImageTexture>) {
        for p in &self.placed {
            let Some(px) = self.cache.get(&p.id) else { continue };
            let (col, row, cols, rows) = p.rect;
            out.push(GuiImageTexture {
                id: p.id,
                x_px: u32::from(col) * u32::from(cw),
                y_px: u32::from(row) * u32::from(ch),
                width_px: u32::from(cols) * u32::from(cw),
                height_px: u32::from(rows) * u32::from(ch),
                pixel_width: px.w,
                pixel_height: px.h,
                rgba_bytes: px.rgba.clone(),
            });
        }
    }
}

/// Converts a decoded composed grid into quads and glyph runs at `(cw, ch)` pixels per cell. The
/// cell -> primitive rule is the in-process GUI's (`render_workspace_with_cell_size`): one bg quad
/// per cell (fg/bg swapped under reverse), a 1 px underline quad, one glyph run per non-blank cell.
/// The tail of a wide glyph keeps its own background (the TUI blit skips it; a GUI must not).
pub fn grid_to_surface(snap: &GridSnapshot, cw: u16, ch: u16, font_pt: u16, defaults: GuiDefaults, surface: &mut GuiFrameSurface) {
    let (cw, ch) = (cw.max(4), ch.max(8));
    let area = Rect::new(0, 0, snap.cols, snap.rows);
    let mut buf = Buffer::empty(area);
    paint(&mut buf, area, snap);
    surface.viewport_cells = area;
    surface.cell_width_px = cw;
    surface.cell_height_px = ch;
    surface.font_size_pt = font_pt;
    surface.quads.clear();
    surface.glyphs.clear();
    surface.images.clear();
    let (w_f, h_f) = (f32::from(cw), f32::from(ch));
    for (y, row) in snap.grid_rows.iter().enumerate().take(usize::from(snap.rows)) {
        let mut prev_bg = defaults.bg;
        for (x, sc) in row.cells.iter().enumerate().take(usize::from(snap.cols)) {
            let (xu, yu) = (x as u16, y as u16);
            let (x_px, y_px) = (f32::from(xu) * w_f, f32::from(yu) * h_f);
            if sc.width == 0 {
                surface.quads.push(GuiQuadPrimitive { x_px, y_px, width_px: w_f, height_px: h_f, rgba: prev_bg });
                continue;
            }
            let cell = &buf[(xu, yu)];
            let mut fg = ratatui_color_to_rgba(cell.fg, defaults.fg);
            let mut bg = ratatui_color_to_rgba(cell.bg, defaults.bg);
            if cell.modifier.contains(Modifier::REVERSED) {
                std::mem::swap(&mut fg, &mut bg);
            }
            prev_bg = bg;
            surface.quads.push(GuiQuadPrimitive { x_px, y_px, width_px: w_f, height_px: h_f, rgba: bg });
            let underlined = cell.modifier.contains(Modifier::UNDERLINED);
            if underlined {
                // Underline colour/style (curly, double) are dropped, as in the in-process GUI.
                surface.quads.push(GuiQuadPrimitive { x_px, y_px: y_px + h_f - 2.0, width_px: w_f, height_px: 1.0, rgba: fg });
            }
            let sym = cell.symbol();
            if !sym.is_empty() && sym != " " {
                surface.glyphs.push(GuiGlyphRun {
                    row: yu,
                    col: xu,
                    x_px,
                    y_px,
                    cell_width_px: cw,
                    cell_height_px: ch,
                    font_size_pt: font_pt,
                    text: sym.to_string(),
                    fg_rgba: fg,
                    bold: cell.modifier.contains(Modifier::BOLD),
                    italic: cell.modifier.contains(Modifier::ITALIC),
                    underlined,
                });
            }
        }
    }
}

/// One GUI frame from the thin-client state: composed cells, then surfaces as textures on top.
/// `false` (surface untouched) before the first host frame.
pub fn prepare_frame(screen: &mut Screen, surfaces: &GuiSurfaces, cw: u16, ch: u16, font_pt: u16, defaults: GuiDefaults, surface: &mut GuiFrameSurface) -> bool {
    let Some(snap) = screen.snapshot() else { return false };
    grid_to_surface(snap, cw, ch, font_pt, defaults, surface);
    surfaces.push_textures(surface.cell_width_px, surface.cell_height_px, &mut surface.images);
    true
}

/// Most bottom rows a notice may cover (as in the terminal client).
const MAX_NOTICE_LINES: usize = 4;

/// Draws `text` as reversed lines on the bottom rows of an already prepared frame (host
/// restarting, transient messages), like the terminal client's notice line. Glyphs under it are
/// dropped and pixel surfaces are hidden while it shows (the terminal client's rule).
pub fn overlay_notice(surface: &mut GuiFrameSurface, text: &str, defaults: GuiDefaults) {
    let (cols, rows) = (surface.viewport_cells.width, surface.viewport_cells.height);
    if cols == 0 || rows == 0 {
        return;
    }
    let lines = super::blit::wrap_notice(text, usize::from(cols).saturating_sub(2), MAX_NOTICE_LINES.min(usize::from(rows)));
    let top = rows - u16::try_from(lines.len()).unwrap_or(1).min(rows);
    let (cw, ch) = (surface.cell_width_px, surface.cell_height_px);
    let (w_f, h_f) = (f32::from(cw), f32::from(ch));
    surface.glyphs.retain(|g| g.row < top);
    surface.images.clear();
    for (i, line) in lines.iter().enumerate() {
        let row = top + u16::try_from(i).unwrap_or(0);
        let y_px = f32::from(row) * h_f;
        surface.quads.push(GuiQuadPrimitive { x_px: 0.0, y_px, width_px: f32::from(cols) * w_f, height_px: h_f, rgba: defaults.fg });
        for (x, c) in format!(" {line}").chars().enumerate().take(usize::from(cols)) {
            if c == ' ' {
                continue;
            }
            let col = x as u16;
            surface.glyphs.push(GuiGlyphRun {
                row,
                col,
                x_px: f32::from(col) * w_f,
                y_px,
                cell_width_px: cw,
                cell_height_px: ch,
                font_size_pt: surface.font_size_pt,
                text: c.to_string(),
                fg_rgba: defaults.bg,
                bold: false,
                italic: false,
                underlined: false,
            });
        }
    }
}

#[cfg(test)]
#[path = "gui_paint_tests.rs"]
mod tests;
