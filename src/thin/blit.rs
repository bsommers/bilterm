//! Drawing the composed frame on the real terminal, and the terminal-level side effects of host
//! notices (title, bell, OSC 52 clipboard). Ratatui's buffer diff keeps terminal writes minimal.

use ratatui::style::{Modifier, Style};
use ratatui::Frame;

use super::screen::Screen;
use crate::attach::client::ui::paint;

/// Paints the composed grid at the top-left (cropped to the terminal) and, when `notice` is set,
/// one reversed line of text on the bottom row ("host restarting...", transient messages).
pub fn blit(f: &mut Frame, screen: &mut Screen, notice: Option<&str>) {
    let area = f.area();
    if area.width == 0 || area.height == 0 {
        return;
    }
    if let Some(snap) = screen.snapshot() {
        paint(f.buffer_mut(), area, snap);
    }
    if let Some(text) = notice {
        let lines = wrap_notice(text, usize::from(area.width).saturating_sub(2), MAX_NOTICE_LINES.min(usize::from(area.height)));
        let style = Style::default().add_modifier(Modifier::REVERSED);
        let top = area.y + area.height - u16::try_from(lines.len()).unwrap_or(1);
        let buf = f.buffer_mut();
        for (i, l) in lines.iter().enumerate() {
            let y = top + u16::try_from(i).unwrap_or(0);
            let line = format!(" {l} ");
            for x in 0..area.width.min(u16::try_from(line.chars().count()).unwrap_or(u16::MAX)) {
                buf[(area.x + x, y)].reset();
            }
            buf.set_stringn(area.x, y, line, usize::from(area.width), style);
        }
    }
}

/// Most bottom rows a notice may cover.
const MAX_NOTICE_LINES: usize = 4;

/// Greedy word wrap of `text` to `width` columns, at most `max_lines` lines (the last is cut with
/// an ellipsis when the text does not fit). Always at least one line.
pub fn wrap_notice(text: &str, width: usize, max_lines: usize) -> Vec<String> {
    let width = width.max(1);
    let mut lines: Vec<String> = Vec::new();
    let mut cur = String::new();
    for word in text.split_whitespace() {
        let w: String = word.chars().take(width).collect();
        if !cur.is_empty() && cur.chars().count() + 1 + w.chars().count() > width {
            lines.push(std::mem::take(&mut cur));
        }
        if !cur.is_empty() {
            cur.push(' ');
        }
        cur.push_str(&w);
    }
    lines.push(cur);
    let max_lines = max_lines.max(1);
    if lines.len() > max_lines {
        lines.truncate(max_lines);
        let last = lines.last_mut().expect("non-empty");
        while last.chars().count() + 1 > width {
            last.pop();
        }
        last.push('\u{2026}');
    }
    lines
}

/// The `OSC 52` sequence that writes `data_b64` into clipboard `kind`, wrapped for tmux when this
/// client runs inside one. `None` for a selection or payload that is not plain base64 (the host
/// is trusted, but nothing here may smuggle other escapes onto the terminal).
pub fn osc52_sequence(kind: &str, data_b64: &str, inside_tmux: bool) -> Option<String> {
    let kind = if kind.is_empty() { "c" } else { kind };
    let kind_ok = kind.len() <= 8 && kind.bytes().all(|b| matches!(b, b'c' | b'p' | b'q' | b's' | b'0'..=b'7'));
    let data_ok = !data_b64.is_empty()
        && data_b64.len() <= crate::attach::limits::MAX_CLIPBOARD_BYTES
        && data_b64.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='));
    if !(kind_ok && data_ok) {
        return None;
    }
    let seq = format!("\x1b]52;{kind};{data_b64}\x07");
    Some(if inside_tmux { crate::tmux::wrap_tmux_dcs_passthrough(&seq) } else { seq })
}

/// Window title escape (`OSC 2`); `title` is already stripped of control characters.
pub fn title_sequence(title: &str) -> String {
    format!("\x1b]2;{title}\x07")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notices_wrap_to_the_width_and_cap_their_height() {
        assert_eq!(wrap_notice("short", 40, 3), ["short"]);
        let l = wrap_notice("aaa bbb ccc ddd eee", 8, 3);
        assert_eq!(l, ["aaa bbb", "ccc ddd", "eee"]);
        let cut = wrap_notice("aaa bbb ccc ddd eee fff ggg", 8, 2);
        assert_eq!(cut.len(), 2);
        assert!(cut[1].ends_with('\u{2026}') && cut[1].chars().count() <= 8, "{cut:?}");
        assert!(wrap_notice(&"x".repeat(50), 10, 3).iter().all(|l| l.chars().count() <= 10));
        assert_eq!(wrap_notice("", 10, 3), [""]);
    }

    use crate::attach::msg::HostMsg;
    use crate::attach::wire_grid::WireGrid;
    use crate::vt::snapshot::GridSnapshot;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    fn screen_with(rows: &[&str], bold_first: bool) -> Screen {
        let mut g = GridSnapshot::empty(rows.len() as u16, 20);
        for (y, text) in rows.iter().enumerate() {
            let mut x = 0;
            for ch in text.chars() {
                let w = unicode_width::UnicodeWidthChar::width(ch).unwrap_or(1);
                let cell = &mut g.grid_rows[y].cells[x];
                cell.grapheme = ch.to_string();
                cell.width = w as u8;
                cell.bold = bold_first && y == 0;
                if w == 2 {
                    g.grid_rows[y].cells[x + 1].width = 0;
                    g.grid_rows[y].cells[x + 1].grapheme = String::new();
                }
                x += w;
            }
        }
        let mut s = Screen::default();
        s.apply(HostMsg::Snapshot { pane: 0, seq: 1, generation: 1, body: WireGrid::from(&g).to_body() }).unwrap();
        s
    }

    fn row(term: &Terminal<TestBackend>, y: u16) -> String {
        let buf = term.backend().buffer();
        (0..buf.area.width).map(|x| buf[(x, y)].symbol().to_string()).collect::<String>().trim_end().to_string()
    }

    #[test]
    fn blits_text_and_styles_at_the_top_left() {
        let mut s = screen_with(&["hello", "world"], true);
        let mut term = Terminal::new(TestBackend::new(30, 4)).unwrap();
        term.draw(|f| blit(f, &mut s, None)).unwrap();
        assert_eq!((row(&term, 0), row(&term, 1), row(&term, 3)), ("hello".into(), "world".into(), String::new()));
        assert!(term.backend().buffer()[(0, 0)].modifier.contains(Modifier::BOLD));
        assert!(!term.backend().buffer()[(0, 1)].modifier.contains(Modifier::BOLD));
    }

    #[test]
    fn crops_to_a_smaller_terminal_and_survives_degenerate_sizes() {
        let mut s = screen_with(&["abcdefghij", "klmnopqrst"], false);
        let mut term = Terminal::new(TestBackend::new(4, 1)).unwrap();
        term.draw(|f| blit(f, &mut s, None)).unwrap();
        assert_eq!(row(&term, 0), "abcd");
        for (w, h) in [(1, 1), (2, 1), (0, 0)] {
            let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
            term.draw(|f| blit(f, &mut s, Some("host restarting"))).unwrap();
        }
    }

    #[test]
    fn notice_overlays_the_bottom_row_only() {
        let mut s = screen_with(&["top", "", "bottom text"], false);
        let mut term = Terminal::new(TestBackend::new(30, 3)).unwrap();
        term.draw(|f| blit(f, &mut s, Some("host restarting..."))).unwrap();
        assert_eq!(row(&term, 0), "top");
        assert_eq!(row(&term, 2), " host restarting...");
        assert!(term.backend().buffer()[(1, 2)].modifier.contains(Modifier::REVERSED));
    }

    #[test]
    fn wide_characters_and_blank_screen() {
        let mut s = screen_with(&["a字b"], false);
        let mut term = Terminal::new(TestBackend::new(10, 1)).unwrap();
        term.draw(|f| blit(f, &mut s, None)).unwrap();
        // The cell under the wide glyph's tail reads as a blank in the test backend's buffer; the
        // terminal never receives it.
        assert_eq!(row(&term, 0), "a字 b");
        let mut empty = Screen::default();
        term.draw(|f| blit(f, &mut empty, None)).unwrap();
        assert_eq!(row(&term, 0), "");
    }

    #[test]
    fn osc52_is_built_for_valid_payloads_only() {
        assert_eq!(osc52_sequence("c", "aGk=", false).as_deref(), Some("\x1b]52;c;aGk=\x07"));
        assert_eq!(osc52_sequence("", "aGk=", false).as_deref(), Some("\x1b]52;c;aGk=\x07"));
        assert!(osc52_sequence("c", "aGk=", true).unwrap().starts_with("\x1bPtmux;"));
        assert_eq!(osc52_sequence("c", "a\x1b[2Jb", false), None);
        assert_eq!(osc52_sequence("c", "?", false), None);
        assert_eq!(osc52_sequence("x;y", "aGk=", false), None);
        assert_eq!(osc52_sequence("c", "", false), None);
        assert_eq!(title_sequence("t"), "\x1b]2;t\x07");
    }
}
