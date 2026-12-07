//! `:send` grammar, `SendOp` colon round trip, leader `Enter` (Alt+M), the meta prefix and the
//! write guards (headless: `last_pty_write` is what the pane would write to its PTY).

use super::*;
use crate::action::Action;
use crate::colon_command::parse_colon_command;
use crate::input::handle_wm_key_event;
use crate::wm::key_mode::KeyMode;

fn esc(s: &str) -> Result<Vec<u8>, String> {
    parse_escaped(s)
}

#[test]
fn escaped_grammar_accepts_every_documented_escape() {
    assert_eq!(esc("\\em").unwrap(), b"\x1bm");
    assert_eq!(esc("\\Em").unwrap(), b"\x1bm");
    assert_eq!(esc("\\x1bm").unwrap(), b"\x1bm");
    assert_eq!(esc("\\x1Bm").unwrap(), b"\x1bm");
    assert_eq!(esc("\\u{1b}m").unwrap(), b"\x1bm");
    assert_eq!(esc("a\\r\\n\\t\\\\b").unwrap(), b"a\r\n\t\\b");
    assert_eq!(esc("hi there").unwrap(), b"hi there");
    assert_eq!(esc("\u{e9}").unwrap(), "\u{e9}".as_bytes());
    assert_eq!(esc("\\u{1F600}").unwrap(), "\u{1F600}".as_bytes());
    assert_eq!(esc("\\xff").unwrap(), vec![0xff]);
}

#[test]
fn escaped_grammar_rejects_everything_else() {
    for bad in ["", "\\", "a\\", "\\q", "\\0", "\\x1", "\\xZZ", "\\x", "\\u1b", "\\u{}", "\\u{1b", "\\u{1234567}", "\\u{110000}", "\\u{d800}"] {
        assert!(esc(bad).is_err(), "{bad:?} must be rejected");
    }
    assert!(esc("\\q").unwrap_err().contains("unknown escape"));
}

#[test]
fn payload_is_capped() {
    assert!(esc(&"a".repeat(MAX_SEND_BYTES)).is_ok());
    assert!(esc(&"a".repeat(MAX_SEND_BYTES + 1)).unwrap_err().contains("exceeds"));
    assert!(esc(&"\\xff".repeat(MAX_SEND_BYTES + 1)).is_err());
    assert!(parse_hex(&"ab".repeat(MAX_SEND_BYTES + 1)).is_err());
}

#[test]
fn hex_form_is_strict() {
    assert_eq!(parse_hex("1b6d").unwrap(), b"\x1bm");
    assert_eq!(parse_hex(" 1B 6D\n").unwrap(), b"\x1bm");
    for bad in ["", "1", "1b6", "zz", "0x1b", "1b,6d"] {
        assert!(parse_hex(bad).is_err(), "{bad:?} must be rejected");
    }
}

#[test]
fn format_escaped_round_trips_every_byte() {
    let all: Vec<u8> = (0..=255u8).collect();
    assert_eq!(esc(&format_escaped(&all)).unwrap(), all);
    for sample in [&b" lead"[..], b"trail ", b"--flag", b"-", b"\\e literal", b"\x1bm"] {
        assert_eq!(esc(&format_escaped(sample)).unwrap(), sample, "{sample:?}");
    }
    assert_eq!(format_escaped(b"\x1bm"), "\\em");
}

#[test]
fn send_colon_form_round_trips() {
    let ops = [
        SendOp::Bytes(b"\x1bm".to_vec()),
        SendOp::Bytes(b" --x \\ ".to_vec()),
        SendOp::Bytes((0..=255u8).collect()),
        SendOp::Alt(KeyCode::Char('m')),
        SendOp::Alt(KeyCode::Char('M')),
        SendOp::Alt(KeyCode::Enter),
        SendOp::Alt(KeyCode::Char(' ')),
        SendOp::MetaPrefix,
    ];
    for op in ops {
        let form = op.colon_form();
        assert_eq!(parse_colon_command(&form), Some(Ok(Action::Send(op.clone()))), "{form}");
        assert_eq!(Action::Send(op).colon_form_or_summary(), form);
    }
    assert_eq!(parse_colon_command(":send --hex 1b 6d"), Some(Ok(Action::Send(SendOp::Bytes(b"\x1bm".to_vec())))));
    assert_eq!(parse_colon_command(":send --alt enter"), Some(Ok(Action::Send(SendOp::Alt(KeyCode::Enter)))));
}

#[test]
fn send_colon_errors_are_clear() {
    for bad in [":send", ":send --bogus", ":send --alt", ":send --alt Foo", ":send --hex", ":send --hex zz", ":send --meta now", ":send \\q"] {
        assert!(matches!(parse_colon_command(bad), Some(Err(_))), "{bad} must be a parse error");
    }
}

fn ctrl(c: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL)
}

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn press(wm: &mut WindowManager, keys: &[KeyEvent]) {
    for k in keys {
        handle_wm_key_event(wm, *k).unwrap();
    }
}

fn written(wm: &WindowManager) -> Vec<u8> {
    wm.active_pane().last_pty_write().to_vec()
}

#[test]
fn leader_enter_and_leader_ctrl_m_send_alt_m() {
    let mut wm = WindowManager::new_headless(24, 80);
    press(&mut wm, &[ctrl('x'), key(KeyCode::Enter)]);
    assert_eq!(written(&wm), b"\x1bm");
    assert_eq!(wm.key_mode(), KeyMode::Normal);

    let mut wm = WindowManager::new_headless(24, 80);
    press(&mut wm, &[ctrl('x'), ctrl('m')]);
    assert_eq!(written(&wm), b"\x1bm", "kitty/GUI Ctrl+M after the leader is Enter, not the menu");
}

#[test]
fn alt_key_follows_the_programs_kitty_keyboard_mode() {
    let mut wm = WindowManager::new_headless(24, 80);
    wm.active_pane_mut().process_pty_output(b"\x1b[>1u");
    press(&mut wm, &[ctrl('x'), key(KeyCode::Enter)]);
    assert_eq!(written(&wm), b"\x1b[109;3u", "same bytes a real Alt+M would produce");
}

#[test]
fn meta_prefix_sends_the_next_key_as_alt() {
    let mut wm = WindowManager::new_headless(24, 80);
    press(&mut wm, &[ctrl('x'), key(KeyCode::Backspace)]);
    assert_eq!(wm.key_mode(), KeyMode::MetaPending);
    assert!(!wm.which_key_visible());
    press(&mut wm, &[key(KeyCode::Char('m'))]);
    assert_eq!(written(&wm), b"\x1bm");
    assert_eq!(wm.key_mode(), KeyMode::Normal);

    press(&mut wm, &[ctrl('x'), key(KeyCode::Backspace), KeyEvent::new(KeyCode::Char('B'), KeyModifiers::SHIFT)]);
    assert_eq!(written(&wm), b"\x1bB");
    press(&mut wm, &[ctrl('x'), key(KeyCode::Backspace), key(KeyCode::Enter)]);
    assert_eq!(written(&wm), b"\x1b\r");
}

#[test]
fn meta_prefix_esc_and_unsupported_keys_cancel_without_writing() {
    let mut wm = WindowManager::new_headless(24, 80);
    wm.apply(Action::Send(SendOp::MetaPrefix)).unwrap();
    assert!(wm.is_meta_pending());
    press(&mut wm, &[key(KeyCode::Esc)]);
    assert_eq!(wm.key_mode(), KeyMode::Normal);
    assert!(written(&wm).is_empty());

    wm.apply(Action::Send(SendOp::MetaPrefix)).unwrap();
    press(&mut wm, &[ctrl('c')]);
    assert_eq!(wm.key_mode(), KeyMode::Normal);
    assert!(written(&wm).is_empty(), "Ctrl+C under the meta prefix is not forwarded");
}

#[test]
fn colon_send_writes_literal_bytes_and_prot_refuses() {
    let mut wm = WindowManager::new_headless(24, 80);
    let action = parse_colon_command(":send \\e[200~x").unwrap().unwrap();
    wm.apply(action).unwrap();
    assert_eq!(written(&wm), b"\x1b[200~x", "bytes are written as-is, never wrapped");

    let mut wm = WindowManager::new_headless(24, 80);
    wm.active_pane_mut().set_read_only(true);
    wm.apply(Action::Send(SendOp::Alt(KeyCode::Char('m')))).unwrap();
    assert!(written(&wm).is_empty(), "PROT pane refuses");
    let id = wm.active_pane_id();
    assert!(wm.send_bytes_to_pane(id, b"x", None, false).unwrap_err().contains("PROT"));
}

#[test]
fn api_send_refuses_echo_lock_but_local_typing_does_not() {
    let mut wm = WindowManager::new_headless(24, 80);
    wm.active_pane_mut().line_discipline_mut().echo_enabled = false;
    assert!(wm.active_pane().is_injection_password_locked());
    let err = wm.apply_automation(Action::Send(SendOp::Bytes(b"x".to_vec())), Some(std::path::Path::new("/tmp")));
    assert!(err.unwrap_err().contains("ECHO LOCK"));
    assert!(written(&wm).is_empty());

    press(&mut wm, &[ctrl('x'), key(KeyCode::Enter)]);
    assert_eq!(written(&wm), b"\x1bm", "the user typing at the keyboard is not an injection");
}
