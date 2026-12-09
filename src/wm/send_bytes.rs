//! Literal bytes and Alt+key to a pane's PTY (`:send`, leader `Enter` / `Backspace`, the
//! `bytes` / `hex` form of `pane.send_keys`).
//!
//! Built for agents that use Meta chords (Claude Code sends a follow-up message on Meta+M, i.e.
//! `ESC m`) when the host terminal or OS eats the Alt key. Three entry points share one write
//! path, [`WindowManager::send_bytes_to_pane`]:
//!
//! * `Action::Send(SendOp::Bytes)` from `:send <escaped>` / `:send --hex <hex>`;
//! * `Action::Send(SendOp::Alt(key))` from `:send --alt <key>` and leader `Enter` (Meta+M), encoded
//!   exactly like a real Alt keypress (honours the program's kitty keyboard flags);
//! * `Action::Send(SendOp::MetaPrefix)` from `:send --meta` and leader `Backspace`: the next key
//!   is sent as Alt+key (Emacs-style ESC prefix; `Esc` cancels).
//!
//! The escaped-byte grammar ([`parse_escaped`]) is strict:
//!
//! ```text
//! bytes   := item+                  1..=MAX_SEND_BYTES bytes after decoding
//! item    := literal | escape
//! literal := any character except '\'      (sent as its UTF-8 bytes)
//! escape  := '\\'  -> 0x5C            '\e' | '\E' -> 0x1B (ESC)
//!          | '\r'  -> 0x0D            '\n' -> 0x0A          '\t' -> 0x09
//!          | '\xHH'   exactly two hex digits -> that byte
//!          | '\u{H..}' 1..=6 hex digits, a Unicode scalar -> its UTF-8 bytes
//! ```
//!
//! Any other character after `\` (or a trailing lone `\`) is an error. Bytes are never wrapped
//! in bracketed paste: they are keystrokes, not a paste.

use std::time::Instant;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::pane::PaneId;
use crate::wm::WindowManager;
use crate::wm::traffic::{TrafficEndpoint, TrafficKind};

/// Largest decoded payload accepted by `:send` and `pane.send_keys {bytes|hex}`.
pub const MAX_SEND_BYTES: usize = 4096;
/// Largest escaped / hex source text accepted (four source chars per byte covers `\xHH`).
pub const MAX_SEND_SOURCE: usize = MAX_SEND_BYTES * 4;

/// The `:send` operation (`Action::Send`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SendOp {
    /// Literal bytes to the focused pane (`:send <escaped>`, `:send --hex <hex>`).
    Bytes(Vec<u8>),
    /// Alt+`key` to the focused pane, encoded like a real keypress (`:send --alt <key>`).
    Alt(KeyCode),
    /// Arms the meta prefix: the next key goes to the focused pane as Alt+key (`:send --meta`).
    MetaPrefix,
}

/// Usage line shown for every `:send` parse error.
pub const SEND_USAGE: &str = "Usage: :send <bytes> | :send --hex <hex> | :send --alt <key> | :send --meta  (escapes: \\e \\r \\n \\t \\\\ \\xHH \\u{H..})";

impl SendOp {
    /// Canonical `:send` form; parsing it yields `self` again.
    pub fn colon_form(&self) -> String {
        match self {
            Self::Bytes(b) => format!(":send {}", format_escaped(b)),
            Self::Alt(code) => format!(":send --alt {}", key_name(*code).unwrap_or_else(|| "?".to_string())),
            Self::MetaPrefix => ":send --meta".to_string(),
        }
    }

    /// Parses the text after `:send` (`args`, already trimmed).
    pub fn parse_args(args: &str) -> Result<Self, String> {
        let args = args.trim();
        if args.is_empty() {
            return Err(SEND_USAGE.to_string());
        }
        if !args.starts_with("--") {
            return parse_escaped(args).map(Self::Bytes);
        }
        let (flag, value) = args.split_once(char::is_whitespace).map_or((args, ""), |(f, v)| (f, v.trim()));
        match (flag, value.is_empty()) {
            ("--meta", true) => Ok(Self::MetaPrefix),
            ("--hex", false) => parse_hex(value).map(Self::Bytes),
            ("--alt", false) => parse_key_name(value).map(Self::Alt).ok_or_else(|| format!("unknown key `{value}` for :send --alt (a single character or {})", KEY_NAMES.join(", "))),
            _ => Err(format!("{SEND_USAGE}; to send text starting with `--`, write the first `-` as \\x2d")),
        }
    }
}

/// `:send ...` colon parser hook: `Some` when `head` is `send`.
pub fn parse_send_colon(head: &str, rest: &str) -> Option<Result<crate::action::Action, String>> {
    if head != "send" {
        return None;
    }
    let args = rest.trim_start().strip_prefix("send").unwrap_or("");
    Some(SendOp::parse_args(args).map(crate::action::Action::Send))
}

fn too_long() -> String {
    format!("payload exceeds {MAX_SEND_BYTES} bytes")
}

/// Decodes the escaped-byte grammar documented on this module.
pub fn parse_escaped(src: &str) -> Result<Vec<u8>, String> {
    if src.len() > MAX_SEND_SOURCE {
        return Err(too_long());
    }
    let mut out = Vec::with_capacity(src.len());
    let mut it = src.char_indices().peekable();
    while let Some((pos, c)) = it.next() {
        if c != '\\' {
            let mut buf = [0u8; 4];
            out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
            continue;
        }
        let bad = |what: &str| format!("{what} at offset {pos}");
        match it.next().map(|(_, e)| e) {
            None => return Err(bad("trailing lone `\\`")),
            Some('\\') => out.push(b'\\'),
            Some('e' | 'E') => out.push(0x1b),
            Some('r') => out.push(b'\r'),
            Some('n') => out.push(b'\n'),
            Some('t') => out.push(b'\t'),
            Some('x') => {
                let hex: String = (0..2).filter_map(|_| it.next_if(|(_, h)| h.is_ascii_hexdigit()).map(|(_, h)| h)).collect();
                if hex.len() != 2 {
                    return Err(bad("`\\x` needs exactly two hex digits"));
                }
                out.push(u8::from_str_radix(&hex, 16).map_err(|_| bad("bad `\\x` escape"))?);
            }
            Some('u') => {
                if it.next_if(|(_, b)| *b == '{').is_none() {
                    return Err(bad("`\\u` needs braces, e.g. \\u{1b}"));
                }
                let mut hex = String::new();
                while let Some((_, h)) = it.next_if(|(_, h)| h.is_ascii_hexdigit()) {
                    hex.push(h);
                }
                if it.next_if(|(_, b)| *b == '}').is_none() || hex.is_empty() || hex.len() > 6 {
                    return Err(bad("`\\u{..}` needs 1 to 6 hex digits and a closing `}`"));
                }
                let ch = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32).ok_or_else(|| bad("`\\u{..}` is not a Unicode scalar value"))?;
                let mut buf = [0u8; 4];
                out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
            }
            Some(other) => return Err(bad(&format!("unknown escape `\\{other}` (use \\e \\r \\n \\t \\\\ \\xHH \\u{{H..}})"))),
        }
        if out.len() > MAX_SEND_BYTES {
            return Err(too_long());
        }
    }
    check_len(out)
}

fn check_len(out: Vec<u8>) -> Result<Vec<u8>, String> {
    match out.len() {
        0 => Err("nothing to send (empty payload)".to_string()),
        n if n > MAX_SEND_BYTES => Err(too_long()),
        _ => Ok(out),
    }
}

/// Decodes hex digit pairs (`1b6d`, `1b 6d`); ASCII whitespace is ignored, nothing else is allowed.
pub fn parse_hex(src: &str) -> Result<Vec<u8>, String> {
    if src.len() > MAX_SEND_SOURCE {
        return Err(too_long());
    }
    let digits: Vec<u8> = src.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if let Some(b) = digits.iter().find(|b| !b.is_ascii_hexdigit()) {
        return Err(format!("invalid hex character `{}`", char::from(*b)));
    }
    if !digits.len().is_multiple_of(2) {
        return Err("hex needs an even number of digits".to_string());
    }
    let out = digits
        .chunks(2)
        .map(|p| u8::from_str_radix(std::str::from_utf8(p).unwrap_or("00"), 16).unwrap_or(0))
        .collect();
    check_len(out)
}

/// Canonical escaped text for `bytes` (round-trips through [`parse_escaped`]). Printable ASCII
/// stays literal, everything else is escaped; a leading/trailing space and a leading `-` are
/// escaped so the `:send` form survives trimming and flag parsing.
pub fn format_escaped(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    let last = bytes.len().saturating_sub(1);
    for (i, &b) in bytes.iter().enumerate() {
        match b {
            b'\\' => out.push_str("\\\\"),
            0x1b => out.push_str("\\e"),
            b'\r' => out.push_str("\\r"),
            b'\n' => out.push_str("\\n"),
            b'\t' => out.push_str("\\t"),
            b' ' if i == 0 || i == last => out.push_str("\\x20"),
            b'-' if i == 0 => out.push_str("\\x2d"),
            0x20..=0x7e => out.push(char::from(b)),
            _ => out.push_str(&format!("\\x{b:02x}")),
        }
    }
    out
}

/// Named keys accepted by `:send --alt <key>` (plus any single character).
pub const KEY_NAMES: &[&str] = &["Enter", "Tab", "Backspace", "Space", "Up", "Down", "Left", "Right", "Home", "End", "PageUp", "PageDown", "Delete"];

fn named(code: KeyCode) -> Option<&'static str> {
    Some(match code {
        KeyCode::Enter => "Enter",
        KeyCode::Tab => "Tab",
        KeyCode::Backspace => "Backspace",
        KeyCode::Char(' ') => "Space",
        KeyCode::Up => "Up",
        KeyCode::Down => "Down",
        KeyCode::Left => "Left",
        KeyCode::Right => "Right",
        KeyCode::Home => "Home",
        KeyCode::End => "End",
        KeyCode::PageUp => "PageUp",
        KeyCode::PageDown => "PageDown",
        KeyCode::Delete => "Delete",
        _ => return None,
    })
}

/// Name of a key `:send --alt` / the meta prefix supports (`m`, `M`, `Enter`); `None` otherwise.
pub fn key_name(code: KeyCode) -> Option<String> {
    match code {
        KeyCode::Char(c) if c != ' ' && !c.is_control() => Some(c.to_string()),
        other => named(other).map(str::to_string),
    }
}

/// Parses a single character or a [`KEY_NAMES`] entry (case-insensitive).
pub fn parse_key_name(s: &str) -> Option<KeyCode> {
    let mut chars = s.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        return (!c.is_control()).then_some(KeyCode::Char(c));
    }
    KEY_NAMES.iter().find(|n| n.eq_ignore_ascii_case(s)).and_then(|n| {
        [KeyCode::Enter, KeyCode::Tab, KeyCode::Backspace, KeyCode::Char(' '), KeyCode::Up, KeyCode::Down, KeyCode::Left, KeyCode::Right, KeyCode::Home, KeyCode::End, KeyCode::PageUp, KeyCode::PageDown, KeyCode::Delete]
            .into_iter()
            .find(|c| named(*c) == Some(*n))
    })
}

impl WindowManager {
    /// Applies a [`SendOp`] to the focused pane (the `Action::Send` arm). Returns the status line.
    pub fn send_apply(&mut self, op: &SendOp) -> Result<String, String> {
        let id = self.active_pane_id();
        match op {
            SendOp::MetaPrefix => {
                self.set_meta_pending(true);
                if !self.is_meta_pending() {
                    return Err("meta prefix unavailable in Window mode".to_string());
                }
                Ok(format!("META: next key goes to pane #{id} as Alt+<key> · Esc cancels"))
            }
            SendOp::Alt(code) => {
                let name = key_name(*code).ok_or_else(|| "unsupported key for Alt".to_string())?;
                let bytes = self.encode_alt_key(id, *code)?;
                self.send_from_workspace(id, &bytes, &format!("Meta+{name}"))
            }
            SendOp::Bytes(bytes) => self.send_from_workspace(id, bytes, &format_escaped(bytes)),
        }
    }

    /// Bytes a real Alt+`code` keypress produces in pane `id` (cursor, backarrow and kitty modes).
    fn encode_alt_key(&self, id: PaneId, code: KeyCode) -> Result<Vec<u8>, String> {
        let pane = self.pane(id).ok_or_else(|| format!("pane #{id} not found"))?;
        let mut mods = KeyModifiers::ALT;
        if matches!(code, KeyCode::Char(c) if c.is_uppercase()) {
            mods |= KeyModifiers::SHIFT;
        }
        let vt = pane.vt();
        let mut bytes = crate::input::encode_key_to_pty_bytes_full(
            KeyEvent::new(code, mods),
            vt.is_application_cursor(),
            vt.is_backarrow_key_67(),
            vt.kitty_keyboard_flags(),
        );
        // The legacy encoder drops Alt on Enter / Tab / Backspace; Meta is an ESC prefix there.
        if !bytes.starts_with(b"\x1b") {
            bytes.insert(0, 0x1b);
        }
        Ok(bytes)
    }

    /// Keyboard / `:send` path: local keys may type into a password prompt (the user is typing);
    /// an API-originated `:send` (`wm.command`) may not.
    fn send_from_workspace(&mut self, id: PaneId, bytes: &[u8], label: &str) -> Result<String, String> {
        let api = self.is_api_origin();
        let redact = self.pane(id).is_some_and(|p| p.is_injection_password_locked());
        if api && redact {
            return Err(format!("pane #{id} is in !ECHO LOCK password prompt; :send refused"));
        }
        let source = api.then_some(TrafficEndpoint::Api);
        self.send_bytes_to_pane(id, bytes, source, redact)?;
        let shown = if redact { "[redacted]" } else { label };
        Ok(format!("Sent {shown} ({} bytes) to pane #{id}", bytes.len()))
    }

    /// The one write path for `:send`, the meta prefix and `pane.send_keys {bytes|hex}`: refuses
    /// read-only (PROT) and browser panes, writes `bytes` to the PTY unwrapped (no bracketed
    /// paste) and, when `source` is set, records the traffic (`redact` masks the label). The
    /// `!ECHO LOCK` rule is the caller's (the API has an `allow_echo_lock` override).
    pub fn send_bytes_to_pane(&mut self, id: PaneId, bytes: &[u8], source: Option<TrafficEndpoint>, redact: bool) -> Result<(), String> {
        let pane = self.pane_mut(id).ok_or_else(|| format!("pane #{id} not found"))?;
        if pane.is_read_only() {
            return Err(format!("pane #{id} is locked read-only (PROT)"));
        }
        if pane.is_browser_window() {
            return Err(format!("pane #{id} is a browser window, not a terminal"));
        }
        pane.write_input(bytes).map_err(|e| e.to_string())?;
        if let Some(from) = source {
            self.record_traffic_with(from, TrafficEndpoint::Pane(id), TrafficKind::Keys, &format_escaped(bytes), redact, Instant::now());
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "send_bytes_tests.rs"]
mod tests;
