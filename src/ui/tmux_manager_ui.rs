//! Remote tmux manager window renderer and geometry (`Modal::TmuxManager`): remotes -> sessions
//! -> windows tree, one row each, with a clickable hint footer. Draws into the shared ratatui
//! buffer, so the TUI and the GUI show the identical window.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;
use unicode_width::UnicodeWidthStr;

use crate::config::BiltermConfig;
use crate::ui::find_ui::{FindStyles, clean, is_empty, put, rect_end, render_frame, truncate};
use crate::ui::glyphs::GlyphSet;
use crate::ui::theme::ThemePalette;
use crate::wm::tmux_manage_cmd::RemoteTmuxOp;
use crate::wm::tmux_tree::TreeRow;
use crate::wm::{WindowManager, inset_window_frame};

/// Window title (the frame draws it between the borders).
pub const TITLE: &str = " Remote tmux manager ";
/// Minimum workspace area the window needs to be drawn at all.
pub const MIN_AREA: (u16, u16) = (40, 8);
/// Shown when no remote is linked.
pub const EMPTY_MSG: &str = "No remote tmux links (use :ssh-tmux <dest> [session])";

/// Footer hint segments, left to right, and the op a click on each runs.
pub const FOOTER_SEGMENTS: [&str; 8] = [
    "Enter attach/focus",
    "n window",
    "s session",
    "d detach",
    "x kill",
    "r rename",
    "R refresh",
    "Esc close",
];

/// Geometry of the window's inner area; the single source for render and hit-testing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TmuxManagerLayout {
    pub list: Rect,
    pub footer: Rect,
    pub footer_chips: [Rect; 8],
    pub footer_ops: [RemoteTmuxOp; 8],
}

/// Pure geometry for the inner (frame-less) rect `inner`.
pub fn tmux_manager_layout(inner: Rect) -> TmuxManagerLayout {
    let footer_h = u16::from(inner.height > 1);
    let list = Rect::new(inner.x, inner.y, inner.width, inner.height - footer_h);
    let footer = Rect::new(inner.x, inner.y + list.height, inner.width, footer_h);
    let mut x = footer.x;
    let right = rect_end(footer);
    let footer_chips = FOOTER_SEGMENTS.map(|label| {
        let want = label.chars().count() as u16;
        let cx = x.min(right);
        let w = want.min(right - cx);
        x = x.saturating_add(want).saturating_add(2);
        if footer.height == 0 { Rect::new(cx, footer.y, 0, 0) } else { Rect::new(cx, footer.y, w, 1) }
    });
    TmuxManagerLayout {
        list,
        footer,
        footer_chips,
        footer_ops: [
            RemoteTmuxOp::Activate,
            RemoteTmuxOp::NewWindowSel,
            RemoteTmuxOp::NewSessionSel,
            RemoteTmuxOp::DetachSel,
            RemoteTmuxOp::KillSel,
            RemoteTmuxOp::RenameSel,
            RemoteTmuxOp::RefreshSel,
            RemoteTmuxOp::Close,
        ],
    }
}

/// First list row drawn for `selected` in a viewport of `rows` rows (selection rides the bottom).
pub fn viewport_start(selected: usize, rows: usize, total: usize) -> usize {
    selected.min(total.saturating_sub(1)).saturating_sub(rows.saturating_sub(1))
}

/// `[state]` badge text of a row, if it has one.
fn state_badge(row: &TreeRow) -> Option<String> {
    row.state.map(|s| format!("[{s}]"))
}

fn draw_row(buf: &mut Buffer, rect: Rect, row: &TreeRow, selected: bool, st: &FindStyles) {
    let base: Style = if selected { st.selected } else { st.base };
    buf.set_style(rect, base);
    let end = rect_end(rect);
    put(buf, rect.x, rect.y, end, if selected { ">" } else { " " }, if selected { st.selected } else { st.accent });
    let mut x = rect.x.saturating_add(2 + 2 * u16::from(row.depth));
    x = put(buf, x, rect.y, end, if row.marker { "* " } else { "  " }, if selected { base } else { st.accent });
    let badge = state_badge(row);
    let badge_w = badge.as_deref().map_or(0, |b| UnicodeWidthStr::width(b) + 1);
    let room = usize::from(end.saturating_sub(x)).saturating_sub(badge_w);
    let label = truncate(&clean(&row.label), room, st.ellipsis());
    x = put(buf, x, rect.y, end, &label, base);
    if let Some(b) = badge {
        put(buf, x.saturating_add(1), rect.y, end, &b, if selected { base } else { st.dim });
    }
}

/// Draws the manager window when `Modal::TmuxManager` is open.
pub(super) fn render_tmux_manager(
    wm: &WindowManager,
    workspace_area: Rect,
    cfg: &BiltermConfig,
    palette: &ThemePalette,
    glyphs: &GlyphSet,
    buf: &mut Buffer,
) {
    let Some((selected, _)) = wm.tmux_manager_state() else { return };
    let Some(outer) = wm.active_modal_rect(workspace_area) else { return };
    render_frame(TITLE, outer, workspace_area, cfg, palette, glyphs, buf);
    let inner = inset_window_frame(outer);
    if is_empty(inner) {
        return;
    }
    let st = FindStyles::new(cfg, palette, glyphs);
    buf.set_style(inner, st.base);
    let layout = tmux_manager_layout(inner);
    let rows = wm.tmux_tree_rows();
    if !is_empty(layout.list) {
        if rows.is_empty() {
            put(buf, layout.list.x, layout.list.y, rect_end(layout.list), EMPTY_MSG, st.dim);
        } else {
            let h = usize::from(layout.list.height);
            let start = viewport_start(selected, h, rows.len());
            for (i, row) in rows.iter().enumerate().skip(start).take(h) {
                let r = Rect::new(layout.list.x, layout.list.y + (i - start) as u16, layout.list.width, 1);
                draw_row(buf, r, row, i == selected, &st);
            }
        }
    }
    for (chip, label) in layout.footer_chips.iter().zip(FOOTER_SEGMENTS) {
        if !is_empty(*chip) {
            put(buf, chip.x, chip.y, rect_end(*chip), label, st.chip);
        }
    }
}
