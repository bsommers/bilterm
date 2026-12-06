//! GROUPS window TUI renderer (milestone AV, AV0). Draws only from [`GroupViewLayout`]; never
//! computes its own rect. All text from sessions and windows goes through `sanitize_display`.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};

use crate::config::BiltermConfig;
use crate::ui::chrome::{render_borland_frame_styled, render_drop_shadow_styled};
use crate::ui::design::DesignTokens;
use crate::ui::glyphs::GlyphSet;
use crate::ui::occlusion::occlude_rect;
use crate::ui::theme::ThemePalette;
use crate::ui::traffic_monitor_ui::{fill, put};
use crate::ui::visual_style::{apply_frosted_glass_surface, render_liquid_ambient_halo};
use crate::vt::sanitize_display;
use crate::wm::WindowManager;
use crate::wm::agent_state::AgentState;
use crate::wm::group_view::geometry::{GroupBadge, GroupViewLayout, MIN_RENDER_H, MIN_RENDER_W, group_view_layout};
use crate::wm::group_view::model::{GroupViewModel, RowKind, SessionStatus, ViewRow};

/// Footer hint line.
pub const FOOTER_HINT: &str = "Enter:open Space:fold */-:all j/k:move P/D:pin/dock Esc:pane q:close";

/// Row text left of the badge: marker, label and (for windows) the state word.
pub fn row_text(r: &ViewRow) -> String {
    match &r.kind {
        RowKind::Session { status, expanded, windows } => {
            let marker = if *windows == 0 { "  " } else if *expanded { "v " } else { "> " };
            let tag = match status {
                SessionStatus::Active => " (active)",
                SessionStatus::Parked => " (parked)",
                SessionStatus::Saved => " (saved)",
            };
            format!("{marker}{}{tag}", r.label)
        }
        RowKind::Pane { state, .. } => {
            let id = match &r.node {
                crate::wm::group_view::NodeRef::Pane(_, id) => *id,
                crate::wm::group_view::NodeRef::Session(_) => 0,
            };
            let word = state.map_or("-", AgentState::as_str);
            let bang = if state.is_some_and(AgentState::is_attention) { " !" } else { "" };
            format!("  #{id} {}  {word}{bang}", r.label)
        }
    }
}

/// Detail pane lines for the selected row (plain text, already sanitised).
pub fn detail_lines(model: &GroupViewModel, sel: Option<&ViewRow>) -> Vec<String> {
    let Some(r) = sel else {
        return vec!["(nothing selected)".to_string()];
    };
    match (&r.node, &r.kind) {
        (_, RowKind::Session { status, windows, .. }) => {
            let ru = &r.rollup;
            vec![
                format!("Node: {}", r.label),
                format!("kind: session ({})", status.as_str()),
                format!("windows: {windows}"),
                format!("rollup: errored {} blocked {}", ru.errored, ru.blocked),
                format!("  done {} working {} idle {}", ru.done, ru.working, ru.idle),
                format!("sessions in view: {}", model.sessions.len()),
            ]
        }
        (crate::wm::group_view::NodeRef::Pane(s, id), RowKind::Pane { state, focused }) => vec![
            format!("Node: #{id} {}", r.label),
            "kind: window".to_string(),
            format!("session: {}", sanitize_display(s, 40)),
            format!("state: {}", state.map_or("untracked", AgentState::as_str)),
            format!("focused: {}", if *focused { "yes" } else { "no" }),
        ],
        _ => Vec::new(),
    }
}

/// Renders the GROUPS window when open.
pub fn render_group_view(
    wm: &WindowManager,
    workspace_area: Rect,
    cfg: &BiltermConfig,
    palette: &ThemePalette,
    glyphs: &GlyphSet,
    buf: &mut Buffer,
) {
    let Some(lay) = group_view_layout(wm, workspace_area) else {
        return;
    };
    let rect = lay.outer.intersection(buf.area);
    if rect != lay.outer || rect.width < MIN_RENDER_W || rect.height < MIN_RENDER_H {
        return;
    }
    if cfg.liquid_glass {
        render_liquid_ambient_halo(buf, rect, workspace_area, palette);
    } else if cfg.drop_shadows {
        render_drop_shadow_styled(buf, rect, workspace_area, cfg.shadow_style, palette);
    }
    occlude_rect(buf, rect);
    let tokens = DesignTokens::from_palette(palette);
    let bg = Style::default().fg(tokens.text_primary).bg(palette.window_frame_bg);
    fill(buf, rect, rect, bg);
    if cfg.is_glass() {
        apply_frosted_glass_surface(buf, rect, palette.window_frame_bg, palette);
    }
    let st = wm.group_view();
    let title = format!(" GROUPS [tree]{} ", if st.docked { " [docked]" } else { "" });
    render_borland_frame_styled(rect, &title, st.captures_input(), cfg.window_outline, palette, glyphs, buf);
    draw_badges(&lay, wm, palette, buf);
    draw_body(&lay, wm, &tokens, bg, buf);
}

fn draw_badges(lay: &GroupViewLayout, wm: &WindowManager, palette: &ThemePalette, buf: &mut Buffer) {
    if lay.outer.width < 20 {
        return;
    }
    let st = wm.group_view();
    let badge = Style::default()
        .fg(palette.controls_fg.unwrap_or(palette.title_fg))
        .bg(palette.window_frame_bg)
        .add_modifier(Modifier::BOLD);
    for (b, x) in &lay.badges {
        let g = match b {
            GroupBadge::Pin if st.pinned => "[•]",
            GroupBadge::Pin => "[o]",
            GroupBadge::Dock => "[□]",
            GroupBadge::Close => "[×]",
        };
        put(buf, lay.outer, *x, lay.outer.y, g, badge);
    }
}

fn draw_body(lay: &GroupViewLayout, wm: &WindowManager, tokens: &DesignTokens, bg: Style, buf: &mut Buffer) {
    let st = wm.group_view();
    let model = wm.group_view_model();
    let inner = lay.inner;
    let muted = bg.fg(tokens.text_muted);
    let accent = bg.fg(tokens.accent).add_modifier(Modifier::BOLD);

    let total = model.total_rollup().badge();
    let head = format!("session: {} {total}", sanitize_display(&wm.config().history_session, 40));
    put(buf, inner, inner.x, lay.header_y, head.trim_end(), bg);

    if model.rows.is_empty() {
        put(buf, lay.tree, lay.tree.x, lay.tree.y, " (no sessions)", muted);
    }
    for i in 0..usize::from(lay.rows_h) {
        let idx = st.scroll + i;
        let Some(r) = model.rows.get(idx) else { break };
        let y = lay.tree.y + i as u16;
        let sel = st.selected.as_ref() == Some(&r.node);
        let rs = if sel { bg.bg(tokens.surface_raised).add_modifier(Modifier::REVERSED) } else { bg };
        fill(buf, lay.tree, Rect::new(lay.tree.x, y, lay.tree.width, 1), rs);
        let text = row_text(r);
        let row_style = match &r.kind {
            RowKind::Session { .. } => rs.add_modifier(Modifier::BOLD),
            RowKind::Pane { state: Some(AgentState::Errored), .. } => rs.fg(tokens.danger),
            RowKind::Pane { state: Some(AgentState::Blocked), .. } => rs.fg(tokens.warning),
            RowKind::Pane { state: Some(AgentState::Working), .. } => rs.fg(tokens.success),
            RowKind::Pane { .. } => rs,
        };
        put(buf, lay.tree, lay.tree.x, y, &text, row_style);
        if let RowKind::Session { .. } = r.kind {
            let b = r.rollup.badge();
            let w = b.chars().count() as u16;
            if w > 0 && lay.tree.width > w + 2 {
                put(buf, lay.tree, lay.tree.x + lay.tree.width - w - 1, y, &b, row_style);
            }
        }
    }
    if model.truncated {
        put(buf, inner, inner.x, lay.footer_y.saturating_sub(1), "... more rows not shown", muted);
    }

    if let Some(d) = lay.detail {
        for y in d.y..d.y + d.height {
            put(buf, inner, d.x.saturating_sub(1), y, "|", muted);
        }
        let sel = st.selected.as_ref().and_then(|n| model.rows.iter().find(|r| &r.node == n));
        for (i, line) in detail_lines(&model, sel).iter().enumerate() {
            if i as u16 >= d.height {
                break;
            }
            put(buf, d, d.x, d.y + i as u16, line, if i == 0 { accent } else { bg });
        }
    }

    let hint = st.status.as_deref().unwrap_or(FOOTER_HINT);
    put(buf, inner, inner.x, lay.footer_y, &sanitize_display(hint, 120), muted);
}
