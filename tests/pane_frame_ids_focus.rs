//! Pane frame top bar: every pane shows its id chip (pane id, tmux pane, mail name), the focused
//! pane is unmistakable (heavier outline, bold border, `● ACTIVE` chip), and narrow panes keep the
//! ids ahead of the title.

use bilterm::colon_command::parse_colon_command;
use bilterm::ui::design::{AppearanceProfile, TitlePolicy};
use bilterm::ui::{WorkspaceWidget, buffer_to_snapshot_string};
use bilterm::wm::{SplitDirection, WindowManager};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Modifier;
use ratatui::widgets::Widget;

/// Two panes side by side with OSC 2 titles; pane 2 (the new split) has focus.
fn two_panes(cols: u16, rows: u16) -> (WindowManager, Rect) {
    let mut wm = WindowManager::new_headless(rows, cols);
    let area = Rect::new(0, 0, cols, rows);
    wm.pane_mut(1).unwrap().process_pty_output(b"\x1b]2;alpha\x07");
    let p2 = wm.split_focused(SplitDirection::Vertical).unwrap();
    wm.pane_mut(p2).unwrap().process_pty_output(b"\x1b]2;beta\x07");
    wm.resize_all(area).unwrap();
    (wm, area)
}

fn render(wm: &WindowManager, area: Rect) -> Buffer {
    let mut buf = Buffer::empty(area);
    WorkspaceWidget::new(wm).render(area, &mut buf);
    buf
}

/// First row holding pane frame tops (modern looks put the navigator pills above the panes).
fn top_row(buf: &Buffer) -> String {
    let text = buffer_to_snapshot_string(buf);
    text.lines()
        .find(|l| l.starts_with(['┌', '╔', '╭', '┏']))
        .unwrap_or_default()
        .to_string()
}

fn colon(wm: &mut WindowManager, cmd: &str) {
    let action = parse_colon_command(cmd)
        .unwrap_or_else(|| panic!("not a colon command: {cmd}"))
        .unwrap_or_else(|e| panic!("parse error for {cmd}: {e}"));
    wm.apply(action).unwrap();
}

#[test]
fn legacy_two_panes_show_ids_on_both_and_mark_the_focused_one() {
    let (mut wm, area) = two_panes(80, 8);
    wm.agent_mail_mut().register_name(2, "claude-2").unwrap();
    let buf = render(&wm, area);
    let top = top_row(&buf);
    let (left, right) = top.split_at(top.char_indices().nth(40).unwrap().0);
    assert!(left.contains(" #1 ") && left.contains("alpha"), "{left}");
    assert!(!left.contains("ACTIVE"), "{left}");
    assert!(right.contains(" #2 claude-2 ") && right.contains("● ACTIVE"), "{right}");
    assert!(left.starts_with('┌') && right.starts_with('╔'), "{top}");
    // Bold border on the focused pane only.
    assert!(buf[(40, 3)].modifier.contains(Modifier::BOLD));
    assert!(!buf[(0, 3)].modifier.contains(Modifier::BOLD));
    insta::assert_snapshot!("legacy_two_panes", buffer_to_snapshot_string(&buf));
}

#[test]
fn modern_focused_title_policy_still_shows_ids_on_unfocused_panes() {
    let (mut wm, area) = two_panes(80, 8);
    colon(&mut wm, ":modern on");
    wm.config_mut().appearance.profile = Some(AppearanceProfile::Obsidian);
    wm.config_mut().appearance.title = Some(TitlePolicy::Focused);
    wm.agent_mail_mut().register_name(1, "shell-1").unwrap();
    let buf = render(&wm, area);
    let top = top_row(&buf);
    let (left, right) = top.split_at(top.char_indices().nth(40).unwrap().0);
    assert!(left.contains(" #1 shell-1 ") && !left.contains("alpha"), "{left}");
    assert!(right.contains(" #2 ") && right.contains("ACTIVE") && right.contains("beta"), "{right}");
    // Heavy outline on the focused pane, rounded on the other.
    assert!(right.starts_with('┏') && left.starts_with('╭'), "{top}");
    println!("{}", buffer_to_snapshot_string(&buf));
    insta::assert_snapshot!("modern_focused_policy", buffer_to_snapshot_string(&buf));
}

#[test]
fn narrow_panes_keep_marker_and_ids_ahead_of_the_title() {
    let mut wm = WindowManager::new_headless(8, 44);
    let area = Rect::new(0, 0, 44, 8);
    wm.pane_mut(1).unwrap().process_pty_output(b"\x1b]2;a rather long window title\x07");
    let p2 = wm.split_focused(SplitDirection::Vertical).unwrap();
    wm.pane_mut(p2).unwrap().process_pty_output(b"\x1b]2;another long title\x07");
    wm.agent_mail_mut().register_name(p2, "claude-2").unwrap();
    wm.resize_all(area).unwrap();
    let buf = render(&wm, area);
    let top = top_row(&buf);
    assert!(top.contains(" #1 ") && top.contains("…"), "{top}");
    assert!(top.contains(" #2 claude-2 ") && top.contains('●'), "{top}");
    insta::assert_snapshot!("narrow_two_panes", buffer_to_snapshot_string(&buf));
}

#[test]
fn title_none_hides_the_chips() {
    let (mut wm, area) = two_panes(80, 8);
    colon(&mut wm, ":modern on");
    wm.config_mut().appearance.profile = Some(AppearanceProfile::Obsidian);
    wm.config_mut().appearance.title = Some(TitlePolicy::None);
    let top = top_row(&render(&wm, area));
    assert!(!top.contains("#1") && !top.contains("#2") && !top.contains("ACTIVE"), "{top}");
}
