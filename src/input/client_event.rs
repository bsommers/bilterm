//! Host-side entry for v2 composed-mode input (`docs/plans/thin-client-ui.md`, PR 3): converts a
//! wire [`ClientEvent`] into the crossterm event the in-process loop would have seen and feeds it
//! to the same `handle_wm_*` functions `App::dispatch_crossterm_event` calls, so a thin client and
//! the in-process UI cannot drift. Everything the WM does still lowers to `Action`/`apply`.

use crossterm::event::{
    KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers, MouseButton as CtButton, MouseEvent, MouseEventKind,
};
use ratatui::layout::Rect;

use super::{handle_wm_key_event, handle_wm_mouse_event, handle_wm_paste_event};
use crate::attach::compose::*;
use crate::wm::WindowManager;

/// Wire modifier bitmask to crossterm modifiers (unknown bits are rejected by `validate`).
pub fn mods_from_wire(mods: u8) -> KeyModifiers {
    let mut m = KeyModifiers::empty();
    for (bit, flag) in [
        (MOD_SHIFT, KeyModifiers::SHIFT),
        (MOD_CTRL, KeyModifiers::CONTROL),
        (MOD_ALT, KeyModifiers::ALT),
        (MOD_SUPER, KeyModifiers::SUPER),
        (MOD_HYPER, KeyModifiers::HYPER),
        (MOD_META, KeyModifiers::META),
    ] {
        if mods & bit != 0 {
            m |= flag;
        }
    }
    m
}

fn code_from_wire(code: &str) -> Option<KeyCode> {
    let mut chars = code.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        return Some(KeyCode::Char(c));
    }
    Some(match code {
        "enter" => KeyCode::Enter,
        "tab" => KeyCode::Tab,
        "backtab" => KeyCode::BackTab,
        "backspace" => KeyCode::Backspace,
        "esc" => KeyCode::Esc,
        "left" => KeyCode::Left,
        "right" => KeyCode::Right,
        "up" => KeyCode::Up,
        "down" => KeyCode::Down,
        "home" => KeyCode::Home,
        "end" => KeyCode::End,
        "pageup" => KeyCode::PageUp,
        "pagedown" => KeyCode::PageDown,
        "insert" => KeyCode::Insert,
        "delete" => KeyCode::Delete,
        "capslock" => KeyCode::CapsLock,
        "scrolllock" => KeyCode::ScrollLock,
        "numlock" => KeyCode::NumLock,
        "printscreen" => KeyCode::PrintScreen,
        "pause" => KeyCode::Pause,
        "menu" => KeyCode::Menu,
        "null" => KeyCode::Null,
        f => KeyCode::F(f.strip_prefix('f')?.parse().ok()?),
    })
}

/// Crossterm key event for a wire key; `None` for an unknown code. A single-char `text` wins over
/// `code` (the composed character, e.g. after a dead key); longer text is handled as a paste.
pub fn key_from_wire(code: &str, mods: u8, kind: KeyKind, text: Option<&str>) -> Option<KeyEvent> {
    let mut code = code_from_wire(code)?;
    if let (KeyCode::Char(_), Some(t)) = (code, text) {
        let mut it = t.chars();
        if let (Some(c), None) = (it.next(), it.next()) {
            code = KeyCode::Char(c);
        }
    }
    let kind = match kind {
        KeyKind::Press => KeyEventKind::Press,
        KeyKind::Repeat => KeyEventKind::Repeat,
        KeyKind::Release => KeyEventKind::Release,
    };
    Some(KeyEvent { code, modifiers: mods_from_wire(mods), kind, state: KeyEventState::NONE })
}

/// Crossterm mouse event for a wire mouse event (a button-less press/release/drag is the left one).
pub fn mouse_from_wire(kind: MouseKind, button: Option<MouseButton>, col: u16, row: u16, mods: u8) -> MouseEvent {
    let b = match button.unwrap_or(MouseButton::Left) {
        MouseButton::Left => CtButton::Left,
        MouseButton::Middle => CtButton::Middle,
        MouseButton::Right => CtButton::Right,
    };
    let kind = match kind {
        MouseKind::Down => MouseEventKind::Down(b),
        MouseKind::Up => MouseEventKind::Up(b),
        MouseKind::Drag => MouseEventKind::Drag(b),
        MouseKind::Moved => MouseEventKind::Moved,
        MouseKind::ScrollUp => MouseEventKind::ScrollUp,
        MouseKind::ScrollDown => MouseEventKind::ScrollDown,
        MouseKind::ScrollLeft => MouseEventKind::ScrollLeft,
        MouseKind::ScrollRight => MouseEventKind::ScrollRight,
    };
    MouseEvent { kind, column: col, row, modifiers: mods_from_wire(mods) }
}

/// Shows a handler error in the active pane's status line, like `App::report_event_error`.
fn report(wm: &mut WindowManager, err: crate::error::BiltermError) {
    wm.active_pane_mut().set_status_message(Some(format!("Input error: {err}")));
}

/// Feeds one key/mouse/focus event into the real input paths of `wm`; `screen` is the viewport
/// the composed frame was rendered at. `Paste` and `Resize` are not handled here (the plane
/// reassembles chunked pastes and the size owner handles resizes). Never fails and never quits
/// the host: a handler error becomes a status message. Returns `true` when the event asked to
/// quit (`AppAction::Quit`): the host never quits itself, the caller detaches that client (or
/// ends the host after `:quit --end`).
pub fn dispatch_client_event(wm: &mut WindowManager, ev: &ClientEvent, screen: Rect) -> bool {
    let result = match ev {
        ClientEvent::Key { code, mods, kind, text } => {
            if matches!(kind, KeyKind::Release) {
                return false;
            }
            if let Some(t) = text.as_deref().filter(|t| t.chars().nth(1).is_some()) {
                return dispatch_client_paste(wm, t);
            }
            let Some(key) = key_from_wire(code, *mods, *kind, text.as_deref()) else { return false };
            wm.pane_mail_on_local_key();
            handle_wm_key_event(wm, key)
        }
        ClientEvent::Mouse { kind, button, col, row, mods } => {
            handle_wm_mouse_event(wm, mouse_from_wire(*kind, *button, *col, *row, *mods), screen)
        }
        ClientEvent::Paste { .. } | ClientEvent::Focus { .. } | ClientEvent::Resize { .. } => return false,
    };
    settle(wm, result)
}

/// Reports a handler error and says whether the handler asked to quit.
fn settle(wm: &mut WindowManager, result: crate::error::Result<super::AppAction>) -> bool {
    match result {
        Ok(a) => a == super::AppAction::Quit,
        Err(e) => {
            report(wm, e);
            false
        }
    }
}

/// A complete (reassembled) paste, as `Event::Paste` in the in-process loop. Same return as
/// [`dispatch_client_event`].
pub fn dispatch_client_paste(wm: &mut WindowManager, text: &str) -> bool {
    let result = handle_wm_paste_event(wm, text);
    settle(wm, result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_map_like_crossterm() {
        let k = key_from_wire("a", MOD_CTRL | MOD_ALT, KeyKind::Press, None).unwrap();
        assert_eq!((k.code, k.modifiers), (KeyCode::Char('a'), KeyModifiers::CONTROL | KeyModifiers::ALT));
        assert_eq!(key_from_wire("f12", 0, KeyKind::Repeat, None).unwrap().code, KeyCode::F(12));
        assert_eq!(key_from_wire("pageup", MOD_SHIFT, KeyKind::Press, None).unwrap().code, KeyCode::PageUp);
        assert_eq!(key_from_wire("a", 0, KeyKind::Press, Some("é")).unwrap().code, KeyCode::Char('é'));
        assert!(key_from_wire("bogus", 0, KeyKind::Press, None).is_none());
        assert_eq!(mods_from_wire(MOD_SUPER | MOD_HYPER | MOD_META).bits(), (KeyModifiers::SUPER | KeyModifiers::HYPER | KeyModifiers::META).bits());
    }

    #[test]
    fn mouse_maps_buttons_and_scrolls() {
        let m = mouse_from_wire(MouseKind::Down, None, 3, 4, 0);
        assert_eq!((m.kind, m.column, m.row), (MouseEventKind::Down(CtButton::Left), 3, 4));
        assert_eq!(mouse_from_wire(MouseKind::Drag, Some(MouseButton::Right), 0, 0, 0).kind, MouseEventKind::Drag(CtButton::Right));
        assert_eq!(mouse_from_wire(MouseKind::ScrollLeft, None, 0, 0, MOD_SHIFT).modifiers, KeyModifiers::SHIFT);
    }

    #[test]
    fn release_focus_and_resize_are_not_input() {
        let mut wm = WindowManager::new_headless(24, 80);
        let before = wm.host_view().compose(80, 24).cells;
        let area = Rect::new(0, 0, 80, 24);
        for ev in [
            ClientEvent::Key { code: "x".into(), mods: 0, kind: KeyKind::Release, text: None },
            ClientEvent::Focus { gained: true },
            ClientEvent::Resize { cols: 10, rows: 10, px_w: None, px_h: None },
        ] {
            dispatch_client_event(&mut wm, &ev, area);
        }
        assert_eq!(wm.host_view().compose(80, 24).cells, before);
    }
}
