use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::symbols::border;
use ratatui::text::Span;
use ratatui::widgets::{Block, Borders, Widget};
use serde::{Deserialize, Serialize};

use crate::ui::glyphs::GlyphSet;
use crate::ui::theme::ThemePalette;

/// Selectable window and pane outline border styles (`UI-01`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum OutlineStyle {
    /// Classic Borland Turbo Vision double-line border (`╔═╗` / `║`).
    #[default]
    Double,
    /// Single-line solid box border (`┌─┐` / `│`).
    #[serde(alias = "plain", alias = "single")]
    Solid,
    /// Rounded corners with solid lines (`╭─╮` / `│`).
    Rounded,
    /// Heavy/thick box border (`┏━┓` / `┃`).
    Thick,
    /// Light dotted box border (`┌┈┐` / `┊`).
    Dotted,
    /// Light dashed box border (`┌┄┐` / `┆`).
    Dashed,
    /// Quadruple-dash box border (`┏┉┓` / `┋`).
    Quadruple,
    /// Pure 7-bit ASCII box border (`+-+` / `|`).
    Ascii,
}

pub const DOTTED_BORDER_SET: border::Set = border::Set {
    top_left: "┌",
    top_right: "┐",
    bottom_left: "└",
    bottom_right: "┘",
    vertical_left: "┊",
    vertical_right: "┊",
    horizontal_top: "┈",
    horizontal_bottom: "┈",
};

pub const DASHED_BORDER_SET: border::Set = border::Set {
    top_left: "┌",
    top_right: "┐",
    bottom_left: "└",
    bottom_right: "┘",
    vertical_left: "┆",
    vertical_right: "┆",
    horizontal_top: "┄",
    horizontal_bottom: "┄",
};

pub const ASCII_BORDER_SET: border::Set = border::Set {
    top_left: "+",
    top_right: "+",
    bottom_left: "+",
    bottom_right: "+",
    vertical_left: "|",
    vertical_right: "|",
    horizontal_top: "-",
    horizontal_bottom: "-",
};

impl OutlineStyle {
    /// Every selectable outline style in cycle order.
    pub const ALL: [Self; 8] = [
        Self::Double,
        Self::Solid,
        Self::Rounded,
        Self::Thick,
        Self::Dotted,
        Self::Dashed,
        Self::Quadruple,
        Self::Ascii,
    ];

    /// Returns the next outline style in [`OutlineStyle::ALL`] order.
    pub fn next(self) -> Self {
        let idx = Self::ALL.iter().position(|&s| s == self).unwrap_or(0);
        Self::ALL[(idx + 1) % Self::ALL.len()]
    }

    pub fn from_name(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "double" | "dbl" | "borland" => Some(Self::Double),
            "solid" | "plain" | "single" | "line" | "thin" | "light" => Some(Self::Solid),
            "rounded" | "round" => Some(Self::Rounded),
            "thick" | "heavy" | "bold" => Some(Self::Thick),
            "dotted" | "dot" | "dots" => Some(Self::Dotted),
            "dashed" | "dash" | "dashes" => Some(Self::Dashed),
            "quadruple" | "quad" => Some(Self::Quadruple),
            "ascii" => Some(Self::Ascii),
            _ => None,
        }
    }

    pub fn border_set(self) -> border::Set<'static> {
        match self {
            Self::Double => border::DOUBLE,
            Self::Solid => border::PLAIN,
            Self::Rounded => border::ROUNDED,
            Self::Thick => border::THICK,
            Self::Dotted => DOTTED_BORDER_SET,
            Self::Dashed => DASHED_BORDER_SET,
            Self::Quadruple => border::QUADRANT_OUTSIDE,
            Self::Ascii => ASCII_BORDER_SET,
        }
    }
}

/// Selectable DOS-style window/prompt drop-shadow rendering modes (`UI-01`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum ShadowStyle {
    /// No drop shadow.
    None,
    /// Classic Borland Turbo Vision VGA `0x08` translucent attribute shadow (`DarkGray` on `Black`)
    /// that preserves underlying characters.
    #[default]
    Translucent,
    /// Theme-tinted translucent shadow using `palette.shadow_fg` on `palette.shadow_bg` while
    /// preserving underlying characters.
    #[serde(alias = "tinted", alias = "theme")]
    ThemeTinted,
    /// Solid CP437 block/half-block shadow (`█` on right, `▀`/`█` on bottom).
    #[serde(alias = "solid", alias = "block")]
    SolidHalfBlock,
}

impl ShadowStyle {
    pub fn from_name(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "none" | "off" | "false" => Some(Self::None),
            "translucent" | "on" | "true" | "borland" | "vga" => Some(Self::Translucent),
            "tinted" | "theme" | "theme-tinted" => Some(Self::ThemeTinted),
            "solid" | "block" | "solid-half-block" | "cp437" => Some(Self::SolidHalfBlock),
            _ => None,
        }
    }
}

/// Renders a classic Borland Turbo Vision translucent character-cell drop shadow (`UI-01`).
pub fn render_drop_shadow(buf: &mut Buffer, rect: Rect, bounds: Rect) {
    render_drop_shadow_styled(
        buf,
        rect,
        bounds,
        ShadowStyle::Translucent,
        &ThemePalette::default(),
    );
}

/// Renders a themeable/selectable DOS-style drop shadow (`UI-01`):
/// - **2 columns wide** along the right edge (`rect.x + rect.width .. rect.x + rect.width + 2`, `y = rect.y + 1 .. rect.y + rect.height + 1`)
/// - **1 row tall** along the bottom edge (`x = rect.x + 2 .. rect.x + rect.width + 2`, `y = rect.y + rect.height`)
pub fn render_drop_shadow_styled(
    buf: &mut Buffer,
    rect: Rect,
    bounds: Rect,
    shadow_style: ShadowStyle,
    palette: &ThemePalette,
) {
    if shadow_style == ShadowStyle::None || rect.width == 0 || rect.height == 0 {
        return;
    }
    let clamped_bounds = bounds.intersection(buf.area);

    let (fg, bg) = match shadow_style {
        ShadowStyle::None => return,
        ShadowStyle::Translucent => (Color::DarkGray, Color::Black),
        ShadowStyle::ThemeTinted | ShadowStyle::SolidHalfBlock => {
            (palette.shadow_fg, palette.shadow_bg)
        }
    };

    let cell_style = Style::default().fg(fg).bg(bg).remove_modifier(Modifier::BOLD);

    let right_x_start = rect.x.saturating_add(rect.width);
    let right_x_end = right_x_start.saturating_add(2);
    let bottom_y = rect.y.saturating_add(rect.height);

    // 2-column right shadow
    for y in rect.y.saturating_add(1)..=bottom_y {
        for x in right_x_start..right_x_end {
            if x >= clamped_bounds.x
                && x < clamped_bounds.x + clamped_bounds.width
                && y >= clamped_bounds.y
                && y < clamped_bounds.y + clamped_bounds.height
                && let Some(cell) = buf.cell_mut((x, y)) {
                    if shadow_style == ShadowStyle::SolidHalfBlock {
                        cell.set_symbol("█");
                    }
                    cell.set_style(cell_style);
                }
        }
    }

    // 1-row bottom shadow
    if bottom_y >= clamped_bounds.y && bottom_y < clamped_bounds.y + clamped_bounds.height {
        for x in rect.x.saturating_add(2)..right_x_end {
            if x >= clamped_bounds.x && x < clamped_bounds.x + clamped_bounds.width
                && let Some(cell) = buf.cell_mut((x, bottom_y)) {
                    if shadow_style == ShadowStyle::SolidHalfBlock {
                        cell.set_symbol("█");
                    }
                    cell.set_style(cell_style);
                }
        }
    }
}

/// Renders a Borland Turbo Vision window frame (`╔═╗` active / `┌─┐` inactive by default).
pub fn render_borland_frame(
    outer: Rect,
    title: &str,
    active: bool,
    palette: &ThemePalette,
    glyphs: &GlyphSet,
    buf: &mut Buffer,
) {
    let style = if active {
        OutlineStyle::Double
    } else {
        OutlineStyle::Solid
    };
    render_borland_frame_styled(outer, title, active, style, palette, glyphs, buf);
}

/// Renders a Borland Turbo Vision window frame with a selectable `OutlineStyle` (`UI-01`).
pub fn render_borland_frame_styled(
    outer: Rect,
    title: &str,
    active: bool,
    outline: OutlineStyle,
    palette: &ThemePalette,
    glyphs: &GlyphSet,
    buf: &mut Buffer,
) {
    render_borland_frame_ext(outer, title, active, outline, false, palette, glyphs, buf);
}

/// Renders a Borland window frame with selectable `OutlineStyle`, optional bold border,
/// and high-contrast `[_]` minimize / `[□]` maximize / `[X]` close title-bar controls.
#[allow(clippy::too_many_arguments)]
pub fn render_borland_frame_ext(
    outer: Rect,
    title: &str,
    active: bool,
    outline: OutlineStyle,
    bold: bool,
    palette: &ThemePalette,
    glyphs: &GlyphSet,
    buf: &mut Buffer,
) {
    render_frame_core(outer, Some(title), active, outline, bold, palette, glyphs, buf);
}

/// Workspace pane frame without a title: border, `[_][□][X]` controls and resize corner only. The
/// top bar content (id chip, focus chip, title) is painted by `crate::ui::pane_frame`.
#[allow(clippy::too_many_arguments)]
pub fn render_pane_frame_base(
    outer: Rect,
    active: bool,
    outline: OutlineStyle,
    bold: bool,
    palette: &ThemePalette,
    glyphs: &GlyphSet,
    buf: &mut Buffer,
) {
    render_frame_core(outer, None, active, outline, bold, palette, glyphs, buf);
}

/// Colours of the macOS-style `● ● ●` title lights for a frame in focus state `active`.
pub fn traffic_light_colors(active: bool, palette: &ThemePalette) -> [Color; 3] {
    if active && palette.is_tron() {
        [Color::Rgb(255, 159, 28), Color::Rgb(0, 246, 255), Color::Rgb(230, 255, 255)]
    } else if active {
        [Color::Rgb(255, 95, 87), Color::Rgb(254, 188, 46), Color::Rgb(40, 200, 64)]
    } else {
        [Color::Rgb(71, 85, 105); 3]
    }
}

#[allow(clippy::too_many_arguments)]
fn render_frame_core(
    outer: Rect,
    title: Option<&str>,
    active: bool,
    outline: OutlineStyle,
    bold: bool,
    palette: &ThemePalette,
    glyphs: &GlyphSet,
    buf: &mut Buffer,
) {
    if outer.width < 4 || outer.height < 3 {
        return;
    }
    let is_modern = palette.is_modern_look();
    let effective_outline = if is_modern && outline == OutlineStyle::Double {
        OutlineStyle::Rounded
    } else if !active && outline == OutlineStyle::Double {
        OutlineStyle::Solid
    } else {
        outline
    };
    let border_fg = if active {
        palette.active_border_fg
    } else {
        palette.inactive_border_fg
    };
    let frame_bg = palette.window_frame_bg;
    let mut border_style = Style::default().fg(border_fg).bg(frame_bg);
    if bold {
        border_style = border_style.add_modifier(Modifier::BOLD);
    }

    let mut block = Block::default()
        .borders(Borders::ALL)
        .border_set(effective_outline.border_set())
        .border_style(border_style);
    if let Some(title) = title {
        block = block.title(Span::styled(
            format!(" {title} "),
            Style::default()
                .fg(palette.title_fg)
                .bg(frame_bg)
                .add_modifier(Modifier::BOLD),
        ));
    }
    block.render(outer, buf);

    // Color macOS / ZenTerm traffic-light dots (`● ● ●`) at the start of modern window titles
    if is_modern && title.is_some_and(|t| t.starts_with("● ● ●")) && outer.width >= 12 {
        let colors = traffic_light_colors(active, palette);
        for (i, lcol) in colors.into_iter().enumerate() {
            let lx = outer.x + 2 + 2 * i as u16;
            if lx < outer.x + outer.width - 1
                && let Some(cell) = buf.cell_mut((lx, outer.y))
            {
                cell.set_fg(lcol);
            }
        }
    }

    // Top-right [_] minimize, [□] maximize/zoom, and [X] close controls when window is wide enough.
    let ctrl_fg = palette.controls_fg.unwrap_or(palette.title_fg);
    let close_fg = if is_modern {
        Color::Rgb(255, 95, 87)
    } else {
        palette.controls_fg.unwrap_or(Color::Rgb(255, 85, 85))
    };
    if outer.width >= 24 {
        let right_edge = outer.x + outer.width;
        let badges: [(&str, Color); 3] = [
            (glyphs.minimize_badge, ctrl_fg),
            (glyphs.zoom_badge, ctrl_fg),
            (glyphs.close_badge, close_fg),
        ];
        let total: u16 = badges.iter().map(|(b, _)| b.chars().count() as u16).sum();
        let mut x = right_edge.saturating_sub(total + 2);
        for (badge, glyph_fg) in badges {
            for ch in badge.chars() {
                if x < right_edge - 1
                    && let Some(cell) = buf.cell_mut((x, outer.y))
                {
                    let mut sym = [0u8; 4];
                    cell.set_symbol(ch.encode_utf8(&mut sym));
                    let fg = if matches!(ch, '[' | ']') {
                        border_fg
                    } else {
                        glyph_fg
                    };
                    cell.set_style(
                        Style::default()
                            .fg(fg)
                            .bg(frame_bg)
                            .add_modifier(Modifier::BOLD),
                    );
                }
                x += 1;
            }
        }
    }

    // Bottom-right ◢ resize corner
    let br_x = outer.x + outer.width - 1;
    let br_y = outer.y + outer.height - 1;
    if let Some(cell) = buf.cell_mut((br_x, br_y)) {
        cell.set_symbol(glyphs.resize_corner);
        cell.set_style(
            Style::default()
                .fg(ctrl_fg)
                .bg(frame_bg)
                .add_modifier(Modifier::BOLD),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drop_shadow_dims_2col_right_and_1row_bottom_without_erasing_text() {
        let area = Rect::new(0, 0, 20, 10);
        let mut buf = Buffer::empty(area);
        buf.cell_mut((10, 2)).unwrap().set_symbol("S");
        buf.cell_mut((4, 5)).unwrap().set_symbol("B");

        // Window at x=2, y=1, width=8 (right edge = 10), height=4 (bottom edge = 5)
        render_drop_shadow(&mut buf, Rect::new(2, 1, 8, 4), area);

        // Right shadow at (10, 2) preserves "S" and sets DarkGray on Black
        assert_eq!(buf.cell((10, 2)).unwrap().symbol(), "S");
        assert_eq!(buf.cell((10, 2)).unwrap().style().fg, Some(Color::DarkGray));
        assert_eq!(buf.cell((10, 2)).unwrap().style().bg, Some(Color::Black));

        // Bottom shadow at (4, 5) preserves "B" and sets DarkGray on Black
        assert_eq!(buf.cell((4, 5)).unwrap().symbol(), "B");
        assert_eq!(buf.cell((4, 5)).unwrap().style().fg, Some(Color::DarkGray));
    }
}
