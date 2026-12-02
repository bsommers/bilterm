//! Remote tmux manager window: key/colon/mouse parity, modal behaviour and rendering (pub API only).

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::Terminal;
use ratatui::backend::TestBackend;

use bilterm::action::Action;
use bilterm::colon_command::parse_colon_command;
use bilterm::input::handle_wm_key_event as handle_key_event;
use bilterm::input::keymap::tmux_manager_key_action;
use bilterm::input::tmux_manager_keys::lower_tmux_manager_mouse;
use bilterm::ui::tmux_manager_ui::tmux_manager_layout;
use bilterm::ui::{WorkspaceWidget, buffer_to_snapshot_string};
use bilterm::wm::tmux_manage_cmd::RemoteTmuxOp;
use bilterm::wm::WindowManager;
use ratatui::layout::Rect;

fn linked() -> WindowManager {
    let mut wm = WindowManager::new_headless(30, 100);
    wm.connect_ssh_tmux("me@alpha", "main", vec![]).unwrap();
    wm
}

fn render(wm: &WindowManager) -> String {
    let mut t = Terminal::new(TestBackend::new(100, 30)).unwrap();
    t.draw(|f| f.render_widget(WorkspaceWidget::new(wm), f.area())).unwrap();
    buffer_to_snapshot_string(t.backend().buffer())
}

fn act(op: RemoteTmuxOp) -> Action {
    Action::RemoteTmux(op)
}

#[test]
fn key_colon_and_click_lower_to_the_same_action() {
    let key = tmux_manager_key_action(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::NONE));
    let colon = parse_colon_command(":tmux manager new-window").unwrap().unwrap();
    let layout = tmux_manager_layout(Rect::new(1, 1, 98, 10));
    let chip = layout.footer_chips[1]; // "n window"
    let click = MouseEvent { kind: MouseEventKind::Down(MouseButton::Left), column: chip.x, row: chip.y, modifiers: KeyModifiers::NONE };
    let mouse = lower_tmux_manager_mouse(click, &layout, 3, 0).unwrap();
    assert_eq!(key, Some(act(RemoteTmuxOp::NewWindowSel)));
    assert_eq!(colon, act(RemoteTmuxOp::NewWindowSel));
    assert_eq!(mouse, vec![act(RemoteTmuxOp::NewWindowSel)]);
}

#[test]
fn renders_title_rows_marker_and_footer() {
    let mut wm = linked();
    wm.apply(act(RemoteTmuxOp::Open)).unwrap();
    let out = render(&wm);
    assert!(out.contains("Remote tmux manager"), "{out}");
    assert!(out.contains("me@alpha (1 link)"), "{out}");
    assert!(out.contains("main"), "{out}");
    assert!(out.contains("[connecting]"), "{out}");
    assert!(out.contains(">"), "{out}");
    assert!(
        out.contains("Enter attach/focus  n window  s session  d detach  x kill  r rename  R refresh  Esc close"),
        "{out}"
    );
}

#[test]
fn empty_state_message_is_drawn() {
    let mut wm = WindowManager::new_headless(30, 100);
    wm.apply(act(RemoteTmuxOp::Open)).unwrap();
    assert!(render(&wm).contains("No remote tmux links (use :ssh-tmux <dest> [session])"));
}

#[test]
fn keys_drive_the_window_through_the_modal_handler() {
    let mut wm = linked();
    wm.apply(act(RemoteTmuxOp::Open)).unwrap();
    let k = |wm: &mut WindowManager, c| handle_key_event(wm, KeyEvent::new(c, KeyModifiers::NONE)).unwrap();
    k(&mut wm, KeyCode::Down);
    assert_eq!(wm.tmux_manager_state(), Some((1, false)));
    k(&mut wm, KeyCode::Char('x'));
    assert_eq!(wm.tmux_manager_state(), Some((1, true)));
    k(&mut wm, KeyCode::Tab); // swallowed, but any op other than x cancels only via apply: Tab is a no-op
    k(&mut wm, KeyCode::Char('k'));
    assert_eq!(wm.tmux_manager_state(), Some((0, false)));
    // Enter on the session row focuses the link's primary pane and closes.
    k(&mut wm, KeyCode::Down);
    k(&mut wm, KeyCode::Enter);
    assert!(!wm.is_tmux_manager_visible());
    // Chord toggles it open, and closes it again while open.
    let chord = KeyEvent::new(KeyCode::Char('q'), KeyModifiers::CONTROL | KeyModifiers::ALT);
    let r = handle_key_event(&mut wm, chord).unwrap();
    assert!(wm.is_tmux_manager_visible(), "{r:?} {:?}", wm.active_pane().status_message());
    handle_key_event(&mut wm, chord).unwrap();
    assert!(!wm.is_tmux_manager_visible());
}
