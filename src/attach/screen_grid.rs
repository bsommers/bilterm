//! Composed frame -> wire grid: turns the host compositor's ratatui cells into the
//! `GridSnapshot` the `@screen` virtual pane publishes. Lossy only where a terminal cannot
//! carry the attribute (blink, hidden); named ANSI colors become their palette index.

use ratatui::buffer::Cell;
use ratatui::style::{Color, Modifier};
use unicode_width::UnicodeWidthStr;

use crate::vt::snapshot::{CellColor, CellSnapshot, GridSnapshot, RgbTriplet, UnderlineKind};

fn color(c: Color) -> CellColor {
    match c {
        Color::Reset => CellColor::Default,
        Color::Black => CellColor::Indexed(0),
        Color::Red => CellColor::Indexed(1),
        Color::Green => CellColor::Indexed(2),
        Color::Yellow => CellColor::Indexed(3),
        Color::Blue => CellColor::Indexed(4),
        Color::Magenta => CellColor::Indexed(5),
        Color::Cyan => CellColor::Indexed(6),
        Color::Gray => CellColor::Indexed(7),
        Color::DarkGray => CellColor::Indexed(8),
        Color::LightRed => CellColor::Indexed(9),
        Color::LightGreen => CellColor::Indexed(10),
        Color::LightYellow => CellColor::Indexed(11),
        Color::LightBlue => CellColor::Indexed(12),
        Color::LightMagenta => CellColor::Indexed(13),
        Color::LightCyan => CellColor::Indexed(14),
        Color::White => CellColor::Indexed(15),
        Color::Indexed(i) => CellColor::Indexed(i),
        Color::Rgb(r, g, b) => CellColor::Rgb(r, g, b),
    }
}

fn cell_snapshot(c: &Cell, width: u8) -> CellSnapshot {
    let m = c.modifier;
    let sym = c.symbol();
    let underline_color = match c.underline_color {
        Color::Rgb(r, g, b) => Some(RgbTriplet::new(r, g, b)),
        _ => None,
    };
    CellSnapshot {
        grapheme: if sym.is_empty() { " ".to_string() } else { sym.to_string() },
        width,
        fg: color(c.fg),
        bg: color(c.bg),
        underline_color,
        bold: m.contains(Modifier::BOLD),
        dim: m.contains(Modifier::DIM),
        italic: m.contains(Modifier::ITALIC),
        underline: if m.contains(Modifier::UNDERLINED) { UnderlineKind::Single } else { UnderlineKind::None },
        overline: false,
        inverse: m.contains(Modifier::REVERSED),
        strikethrough: m.contains(Modifier::CROSSED_OUT),
    }
}

/// Grid of `cols` x `rows` cells in row-major order, hardware cursor hidden (the TUI paints a
/// software caret into the cells). `generation` must change whenever any cell does.
pub fn cells_to_snapshot(cols: u16, rows: u16, cells: &[Cell], generation: u64) -> GridSnapshot {
    let mut g = GridSnapshot::empty(rows, cols);
    g.cursor.visible = false;
    g.generation = generation;
    let w = usize::from(g.cols);
    for (y, row) in g.grid_rows.iter_mut().enumerate() {
        let mut after_wide = false;
        for (x, out) in row.cells.iter_mut().enumerate() {
            let Some(c) = cells.get(y * w + x) else { break };
            let sym = c.symbol();
            let width = if after_wide || sym.is_empty() { 0 } else { u8::try_from(sym.width().clamp(1, 2)).unwrap_or(1) };
            after_wide = width == 2;
            *out = cell_snapshot(c, width);
        }
    }
    g
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::buffer::Buffer;
    use ratatui::layout::Rect;
    use ratatui::style::Style;

    #[test]
    fn styles_wide_chars_and_colors_survive() {
        let mut b = Buffer::empty(Rect::new(0, 0, 6, 2));
        b.set_string(0, 0, "a字b", Style::default().fg(Color::Red).bg(Color::Rgb(1, 2, 3)).add_modifier(Modifier::BOLD | Modifier::REVERSED));
        b.set_string(0, 1, "z", Style::default().fg(Color::Indexed(200)).add_modifier(Modifier::UNDERLINED));
        let g = cells_to_snapshot(6, 2, &b.content, 9);
        assert_eq!((g.cols, g.rows, g.generation, g.cursor.visible), (6, 2, 9, false));
        let (a, w, tail) = (g.cell(0, 0).unwrap(), g.cell(0, 1).unwrap(), g.cell(0, 2).unwrap());
        assert_eq!((a.grapheme.as_str(), a.width, a.fg, a.bg), ("a", 1, CellColor::Indexed(1), CellColor::Rgb(1, 2, 3)));
        assert!(a.bold && a.inverse && !a.italic);
        assert_eq!((w.grapheme.as_str(), w.width, tail.width), ("字", 2, 0));
        assert_eq!(g.cell(0, 3).unwrap().grapheme, "b");
        let z = g.cell(1, 0).unwrap();
        assert_eq!((z.fg, z.underline), (CellColor::Indexed(200), UnderlineKind::Single));
        assert_eq!(g.row_text(0), "a字b");
    }

    #[test]
    fn short_cell_slice_is_blank_not_a_panic() {
        let g = cells_to_snapshot(4, 3, &[], 1);
        assert_eq!(g.contents(), "");
    }
}
