//! Vertical scrollbar for terminal panes (workspace windows).
//!
//! Placement: on a framed pane the bar sits on the frame's right border column, over the canvas
//! rows minus the rows the border-resize corners own (`outer.y + 1` and `bottom - 2`), so corner
//! resizing keeps working. Unframed panes (`--minimal`, Zen, borderless looks) have no border, so
//! the bar takes the canvas's rightmost column.
//!
//! Thumb size is `visible rows / (scrollback rows + visible rows)` of the track; its position
//! follows `VtParser::scrollback_offset` (`0` = live bottom, thumb at the bottom of the track).
//!
//! The bar is drawn after the cached canvas layer (`canvas_cache`), so it never goes stale. Its
//! scrollback row count comes from `PaneScrollState::scrollbar_rows`, refreshed each tick by
//! `WindowManager::sync_scrollbar_rows` from `poll_all_ptys` (`VtParser::scrollback_used_rows` needs `&mut`).

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use serde::{Deserialize, Serialize};

use crate::config::BiltermConfig;
use crate::pane::CompositePane;
use crate::ui::glyphs::GlyphSet;
use crate::ui::theme::ThemePalette;
use crate::wm::inset_window_frame;

/// `scrollbar` config key (`:set scrollbar auto|on|off`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScrollbarMode {
    /// Shown only while the pane has scrollback history (not on the alternate screen).
    #[default]
    Auto,
    /// Always shown; a dim track without a thumb when there is no history.
    #[serde(alias = "true", alias = "always", alias = "show")]
    On,
    /// Never shown.
    #[serde(alias = "false", alias = "never", alias = "hide")]
    Off,
}

/// The column and rows a pane's scrollbar occupies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScrollbarTrack {
    pub x: u16,
    pub y: u16,
    pub len: u16,
}

impl ScrollbarTrack {
    pub fn contains(&self, col: u16, row: u16) -> bool {
        col == self.x && row >= self.y && row < self.y + self.len
    }
}

/// Thumb cells within a track: `start` rows from the top of the track, `len` rows long.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScrollbarThumb {
    pub start: u16,
    pub len: u16,
}

/// Thumb geometry for a track of `track_len` cells. `None` when there is nothing to scroll.
/// `offset` is rows scrolled back from the live bottom (`0` = bottom); it is clamped to `used`.
pub fn thumb_geometry(track_len: u16, visible: usize, used: usize, offset: usize) -> Option<ScrollbarThumb> {
    if track_len == 0 || used == 0 {
        return None;
    }
    let (track, visible) = (usize::from(track_len), visible.max(1));
    let total = used + visible;
    let len = ((track * visible + total / 2) / total).clamp(1, track);
    let travel = track - len;
    let from_top = used - offset.min(used);
    let start = (travel * from_top + used / 2) / used;
    Some(ScrollbarThumb { start: start as u16, len: len as u16 })
}

/// Inverse of [`thumb_geometry`]: the scrollback offset that puts the thumb's top at `start`.
pub fn offset_for_thumb_start(track_len: u16, visible: usize, used: usize, start: i32) -> usize {
    let Some(thumb) = thumb_geometry(track_len, visible, used, 0) else {
        return 0;
    };
    let travel = usize::from(track_len - thumb.len);
    if travel == 0 {
        return 0;
    }
    let start = start.clamp(0, travel as i32) as usize;
    let from_top = (start * used + travel / 2) / travel;
    used - from_top.min(used)
}

/// Track placement for a pane drawn in `outer` (see the module docs). `None` when too small.
pub fn track_rect(pane: &CompositePane, outer: Rect, framed: bool) -> Option<ScrollbarTrack> {
    if pane.browser_canvas().is_some() || pane.video_canvas().is_some() {
        return None;
    }
    if framed {
        if outer.width <= 2 || outer.height <= 4 {
            return None;
        }
        let canvas = pane.canvas_rect(inset_window_frame(outer));
        let top = canvas.y.max(outer.y + 2);
        let bottom = canvas.bottom().min(outer.bottom().saturating_sub(2));
        (bottom > top).then(|| ScrollbarTrack { x: outer.right() - 1, y: top, len: bottom - top })
    } else {
        let canvas = pane.canvas_rect(outer);
        (canvas.width >= 2 && canvas.height >= 1)
            .then(|| ScrollbarTrack { x: canvas.right() - 1, y: canvas.y, len: canvas.height })
    }
}

/// Whether the bar is drawn for `mode` given the scrollback rows and alternate-screen state.
pub fn is_shown(mode: ScrollbarMode, used: usize, alt_screen: bool) -> bool {
    match mode {
        ScrollbarMode::Off => false,
        ScrollbarMode::On => true,
        ScrollbarMode::Auto => used > 0 && !alt_screen,
    }
}

/// Scrollback rows the thumb accounts for: none on the alternate screen, at least the offset
/// (the cached count can lag one tick behind the parser).
pub fn effective_used(pane: &CompositePane) -> usize {
    if pane.vt().is_alternate_screen() {
        return 0;
    }
    pane.scroll_state().scrollbar_rows.max(pane.vt().scrollback_offset())
}

/// Draws pane `pane`'s scrollbar. Call after the pane (and its frame) has been rendered.
#[allow(clippy::too_many_arguments)]
pub fn render_pane_scrollbar(
    pane: &CompositePane,
    outer: Rect,
    framed: bool,
    active: bool,
    cfg: &BiltermConfig,
    palette: &ThemePalette,
    glyphs: &GlyphSet,
    buf: &mut Buffer,
) {
    let used = effective_used(pane);
    if !is_shown(cfg.scrollbar, used, pane.vt().is_alternate_screen()) {
        return;
    }
    let Some(track) = track_rect(pane, outer, framed) else {
        return;
    };
    let visible = usize::from(pane.vt().size().0);
    let thumb = thumb_geometry(track.len, visible, used, pane.vt().scrollback_offset());
    let track_style = match thumb {
        Some(_) => Style::default().fg(palette.inactive_border_fg),
        None => Style::default().fg(palette.inactive_border_fg).add_modifier(Modifier::DIM),
    };
    let thumb_fg = if active { palette.active_border_fg } else { palette.title_fg };
    for i in 0..track.len {
        let on_thumb = thumb.is_some_and(|t| i >= t.start && i < t.start + t.len);
        if let Some(cell) = buf.cell_mut((track.x, track.y + i)) {
            if on_thumb {
                cell.set_symbol(glyphs.scroll_thumb);
                cell.set_style(Style::default().fg(thumb_fg).remove_modifier(Modifier::DIM));
            } else {
                cell.set_symbol(glyphs.scroll_track);
                cell.set_style(track_style);
            }
        }
    }
}

#[cfg(test)]
#[path = "pane_scrollbar_tests.rs"]
mod tests;
