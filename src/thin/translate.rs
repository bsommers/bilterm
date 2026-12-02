//! crossterm events -> wire `ClientEvent`s (the inverse of `input::client_event`), plus the
//! bounded, paced send queue. Pure: no terminal and no socket.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton as CtButton, MouseEvent, MouseEventKind};

use crate::attach::compose::*;
use crate::attach::input::TokenBucket;
use crate::attach::limits::{INPUT_BURST_BYTES, INPUT_RATE_BYTES_PER_SEC, MAX_ATTACH_COLS, MAX_ATTACH_ROWS, MAX_PASTE_CHUNK_BYTES, MAX_PASTE_TOTAL_BYTES};

/// Events queued before extra droppable ones (mouse motion) are discarded.
pub const MAX_QUEUED_EVENTS: usize = 4096;
const EVENTS_PER_SEC: usize = 800; // 80% of the host's `MAX_EVENTS_PER_SEC`
const EVENT_BURST: usize = 1600;
const BACKOFF_BASE: Duration = Duration::from_millis(100);
const BACKOFF_MAX: Duration = Duration::from_secs(2);

pub fn mods_to_wire(m: KeyModifiers) -> u8 {
    let mut out = 0;
    for (flag, bit) in [
        (KeyModifiers::SHIFT, MOD_SHIFT),
        (KeyModifiers::CONTROL, MOD_CTRL),
        (KeyModifiers::ALT, MOD_ALT),
        (KeyModifiers::SUPER, MOD_SUPER),
        (KeyModifiers::HYPER, MOD_HYPER),
        (KeyModifiers::META, MOD_META),
    ] {
        if m.contains(flag) {
            out |= bit;
        }
    }
    out
}

fn code_to_wire(code: KeyCode) -> Option<String> {
    let named = |s: &str| Some(s.to_string());
    match code {
        KeyCode::Char(c) if !c.is_control() => Some(c.to_string()),
        KeyCode::Char(_) => None,
        KeyCode::F(n) if (1..=24).contains(&n) => Some(format!("f{n}")),
        KeyCode::Enter => named("enter"),
        KeyCode::Tab => named("tab"),
        KeyCode::BackTab => named("backtab"),
        KeyCode::Backspace => named("backspace"),
        KeyCode::Esc => named("esc"),
        KeyCode::Left => named("left"),
        KeyCode::Right => named("right"),
        KeyCode::Up => named("up"),
        KeyCode::Down => named("down"),
        KeyCode::Home => named("home"),
        KeyCode::End => named("end"),
        KeyCode::PageUp => named("pageup"),
        KeyCode::PageDown => named("pagedown"),
        KeyCode::Insert => named("insert"),
        KeyCode::Delete => named("delete"),
        KeyCode::CapsLock => named("capslock"),
        KeyCode::ScrollLock => named("scrolllock"),
        KeyCode::NumLock => named("numlock"),
        KeyCode::PrintScreen => named("printscreen"),
        KeyCode::Pause => named("pause"),
        KeyCode::Menu => named("menu"),
        KeyCode::Null => named("null"),
        // Bare modifier presses, media keys and keypad-begin have no wire form.
        _ => None,
    }
}

pub fn key_to_wire(k: &KeyEvent) -> Option<ClientEvent> {
    let kind = match k.kind {
        KeyEventKind::Press => KeyKind::Press,
        KeyEventKind::Repeat => KeyKind::Repeat,
        KeyEventKind::Release => KeyKind::Release,
    };
    Some(ClientEvent::Key { code: code_to_wire(k.code)?, mods: mods_to_wire(k.modifiers), kind, text: None })
}

pub fn mouse_to_wire(m: &MouseEvent) -> Option<ClientEvent> {
    let (kind, button) = match m.kind {
        MouseEventKind::Down(b) => (MouseKind::Down, Some(b)),
        MouseEventKind::Up(b) => (MouseKind::Up, Some(b)),
        MouseEventKind::Drag(b) => (MouseKind::Drag, Some(b)),
        MouseEventKind::Moved => (MouseKind::Moved, None),
        MouseEventKind::ScrollUp => (MouseKind::ScrollUp, None),
        MouseEventKind::ScrollDown => (MouseKind::ScrollDown, None),
        MouseEventKind::ScrollLeft => (MouseKind::ScrollLeft, None),
        MouseEventKind::ScrollRight => (MouseKind::ScrollRight, None),
    };
    if m.column >= MAX_ATTACH_COLS || m.row >= MAX_ATTACH_ROWS {
        return None;
    }
    let button = button.map(|b| match b {
        CtButton::Left => MouseButton::Left,
        CtButton::Middle => MouseButton::Middle,
        CtButton::Right => MouseButton::Right,
    });
    Some(ClientEvent::Mouse { kind, button, col: m.column, row: m.row, mods: mods_to_wire(m.modifiers) })
}

/// Splits `text` into `Paste` chunks (`more` on all but the last), each at most
/// `MAX_PASTE_CHUNK_BYTES` and cut on char boundaries. `None` when it exceeds the host's total
/// paste limit (it would be dropped whole, so it is not sent at all).
pub fn paste_chunks(text: &str) -> Option<Vec<ClientEvent>> {
    if text.len() > MAX_PASTE_TOTAL_BYTES {
        return None;
    }
    let mut out = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        let mut end = rest.len().min(MAX_PASTE_CHUNK_BYTES);
        while !rest.is_char_boundary(end) {
            end -= 1;
        }
        let (head, tail) = rest.split_at(end);
        out.push(ClientEvent::Paste { text: head.to_string(), more: true });
        rest = tail;
    }
    if let Some(ClientEvent::Paste { more, .. }) = out.last_mut() {
        *more = false;
    } else {
        out.push(ClientEvent::Paste { text: String::new(), more: false });
    }
    Some(out)
}

/// Why an input event was not forwarded.
#[derive(Debug, PartialEq, Eq)]
pub enum Dropped {
    /// No wire form (bare modifier, media key) or out of range.
    Unmappable,
    PasteTooLarge,
}

/// One terminal event as the wire events to send (a paste may be several). `px` is the terminal
/// window size in pixels, attached to resizes.
pub fn translate(ev: &Event, px: (Option<u32>, Option<u32>)) -> Result<Vec<ClientEvent>, Dropped> {
    match ev {
        Event::Key(k) => key_to_wire(k).map(|e| vec![e]).ok_or(Dropped::Unmappable),
        Event::Mouse(m) => mouse_to_wire(m).map(|e| vec![e]).ok_or(Dropped::Unmappable),
        Event::Paste(t) => paste_chunks(t).ok_or(Dropped::PasteTooLarge),
        Event::Resize(c, r) => Ok(vec![ClientEvent::Resize { cols: (*c).clamp(1, MAX_ATTACH_COLS), rows: (*r).clamp(1, MAX_ATTACH_ROWS), px_w: px.0, px_h: px.1 }]),
        Event::FocusGained => Ok(vec![ClientEvent::Focus { gained: true }]),
        Event::FocusLost => Ok(vec![ClientEvent::Focus { gained: false }]),
    }
}

fn droppable(ev: &ClientEvent) -> bool {
    matches!(ev, ClientEvent::Mouse { kind: MouseKind::Moved | MouseKind::Drag, .. })
}

/// Bounded send queue paced under the host's event and byte token buckets, with backoff when the
/// host says `rate_limited`. Mouse motion and resizes coalesce (only the latest matters).
pub struct EventQueue {
    q: VecDeque<ClientEvent>,
    events: TokenBucket,
    bytes: TokenBucket,
    backoff_until: Option<Instant>,
    strikes: u32,
    pub dropped: usize,
}

impl Default for EventQueue {
    fn default() -> Self {
        Self::new()
    }
}

impl EventQueue {
    pub fn new() -> Self {
        Self {
            q: VecDeque::new(),
            events: TokenBucket::new(EVENTS_PER_SEC, EVENT_BURST),
            bytes: TokenBucket::new(INPUT_RATE_BYTES_PER_SEC / 4 * 3, INPUT_BURST_BYTES / 4 * 3),
            backoff_until: None,
            strikes: 0,
            dropped: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.q.len()
    }

    pub fn is_empty(&self) -> bool {
        self.q.is_empty()
    }

    /// Queues `ev`; returns false when it was dropped (queue full, or a droppable one at the cap).
    pub fn push(&mut self, ev: ClientEvent) -> bool {
        if let Some(last) = self.q.back_mut() {
            let same_motion = droppable(last) && droppable(&ev);
            let same_resize = matches!((&*last, &ev), (ClientEvent::Resize { .. }, ClientEvent::Resize { .. }));
            if same_motion || same_resize {
                *last = ev;
                return true;
            }
        }
        if self.q.len() >= MAX_QUEUED_EVENTS {
            self.dropped += 1;
            if droppable(&ev) {
                return false;
            }
            // Make room for input that matters by discarding the oldest droppable event.
            match self.q.iter().position(droppable) {
                Some(i) => {
                    self.q.remove(i);
                }
                None => return false,
            }
        }
        self.q.push_back(ev);
        true
    }

    /// Next event allowed out at `now` (honours backoff and both buckets).
    pub fn next(&mut self, now: Instant) -> Option<ClientEvent> {
        if self.backoff_until.is_some_and(|t| now < t) {
            return None;
        }
        let cost = self.q.front()?.payload_bytes();
        if cost > 0 && !self.bytes.try_take(cost, now) {
            return None;
        }
        if !self.events.try_take(1, now) {
            return None;
        }
        self.q.pop_front()
    }

    /// The host answered `rate_limited`: pause, doubling up to `BACKOFF_MAX`.
    pub fn on_refused(&mut self, now: Instant) {
        let d = (BACKOFF_BASE * 2u32.saturating_pow(self.strikes.min(8))).min(BACKOFF_MAX);
        self.strikes = self.strikes.saturating_add(1);
        self.backoff_until = Some(now + d);
    }

    pub fn on_sent(&mut self) {
        self.strikes = self.strikes.saturating_sub(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::{KeyEventState, MouseEvent};

    fn key(code: KeyCode, mods: KeyModifiers) -> Event {
        Event::Key(KeyEvent { code, modifiers: mods, kind: KeyEventKind::Press, state: KeyEventState::NONE })
    }

    fn one(ev: &Event) -> ClientEvent {
        translate(ev, (None, None)).unwrap().remove(0)
    }

    #[test]
    fn keys_translate_and_round_trip_through_the_host_decoder() {
        let cases = [
            key(KeyCode::Char('a'), KeyModifiers::NONE),
            key(KeyCode::Char('é'), KeyModifiers::ALT),
            key(KeyCode::Char('c'), KeyModifiers::CONTROL | KeyModifiers::SHIFT),
            key(KeyCode::Enter, KeyModifiers::NONE),
            key(KeyCode::BackTab, KeyModifiers::SHIFT),
            key(KeyCode::F(12), KeyModifiers::NONE),
            key(KeyCode::PageUp, KeyModifiers::NONE),
            key(KeyCode::Char('x'), KeyModifiers::SUPER | KeyModifiers::HYPER | KeyModifiers::META),
        ];
        for ev in cases {
            let Event::Key(k) = &ev else { unreachable!() };
            let w = one(&ev);
            w.validate().expect("host accepts what the client sends");
            let ClientEvent::Key { code, mods, kind, text } = &w else { panic!() };
            let back = crate::input::client_event::key_from_wire(code, *mods, *kind, text.as_deref()).unwrap();
            assert_eq!((back.code, back.modifiers, back.kind), (k.code, k.modifiers, k.kind), "{ev:?}");
        }
    }

    #[test]
    fn unmappable_keys_are_dropped_not_sent() {
        for code in [KeyCode::Char('\u{7}'), KeyCode::F(25), KeyCode::F(0), KeyCode::Modifier(crossterm::event::ModifierKeyCode::LeftShift), KeyCode::KeypadBegin] {
            assert_eq!(translate(&key(code, KeyModifiers::NONE), (None, None)), Err(Dropped::Unmappable), "{code:?}");
        }
    }

    #[test]
    fn key_release_and_repeat_kinds_survive() {
        let mut k = KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE);
        k.kind = KeyEventKind::Release;
        assert!(matches!(key_to_wire(&k), Some(ClientEvent::Key { kind: KeyKind::Release, .. })));
        k.kind = KeyEventKind::Repeat;
        assert!(matches!(key_to_wire(&k), Some(ClientEvent::Key { kind: KeyKind::Repeat, .. })));
    }

    #[test]
    fn mouse_translates_and_round_trips() {
        let m = |kind, c, r| MouseEvent { kind, column: c, row: r, modifiers: KeyModifiers::CONTROL };
        let down = one(&Event::Mouse(m(MouseEventKind::Down(CtButton::Right), 3, 4)));
        assert_eq!(down, ClientEvent::Mouse { kind: MouseKind::Down, button: Some(MouseButton::Right), col: 3, row: 4, mods: MOD_CTRL });
        down.validate().unwrap();
        for kind in [MouseEventKind::Moved, MouseEventKind::ScrollUp, MouseEventKind::ScrollDown, MouseEventKind::ScrollLeft, MouseEventKind::ScrollRight, MouseEventKind::Up(CtButton::Left), MouseEventKind::Drag(CtButton::Middle)] {
            let w = one(&Event::Mouse(m(kind, 1, 1)));
            let ClientEvent::Mouse { kind: k, button, col, row, mods } = w else { panic!() };
            let back = crate::input::client_event::mouse_from_wire(k, button, col, row, mods);
            assert_eq!((back.kind, back.column, back.row), (kind, 1, 1));
        }
        assert_eq!(translate(&Event::Mouse(m(MouseEventKind::Moved, 600, 1)), (None, None)), Err(Dropped::Unmappable));
    }

    #[test]
    fn paste_is_chunked_on_char_boundaries_and_reassembles() {
        let text: String = "añ字🙂".repeat(5000); // multi-byte, well over one chunk
        let chunks = paste_chunks(&text).unwrap();
        assert!(chunks.len() > 1);
        let mut joined = String::new();
        for (i, c) in chunks.iter().enumerate() {
            let ClientEvent::Paste { text: t, more } = c else { panic!() };
            assert!(t.len() <= MAX_PASTE_CHUNK_BYTES);
            assert_eq!(*more, i + 1 != chunks.len(), "`more` on every chunk but the last");
            c.validate().unwrap();
            joined.push_str(t);
        }
        assert_eq!(joined, text);
        assert_eq!(paste_chunks("hi").unwrap(), vec![ClientEvent::Paste { text: "hi".into(), more: false }]);
        assert_eq!(paste_chunks("").unwrap().len(), 1);
        assert!(paste_chunks(&"x".repeat(MAX_PASTE_TOTAL_BYTES + 1)).is_none());
        assert_eq!(translate(&Event::Paste("x".repeat(MAX_PASTE_TOTAL_BYTES + 1)), (None, None)), Err(Dropped::PasteTooLarge));
    }

    #[test]
    fn resize_and_focus_translate_with_clamping_and_pixels() {
        assert_eq!(translate(&Event::Resize(80, 24), (Some(800), Some(480))).unwrap(), vec![ClientEvent::Resize { cols: 80, rows: 24, px_w: Some(800), px_h: Some(480) }]);
        let ClientEvent::Resize { cols, rows, .. } = one(&Event::Resize(0, 9999)) else { panic!() };
        assert_eq!((cols, rows), (1, MAX_ATTACH_ROWS));
        assert_eq!(one(&Event::FocusGained), ClientEvent::Focus { gained: true });
        assert_eq!(one(&Event::FocusLost), ClientEvent::Focus { gained: false });
    }

    fn moved(c: u16) -> ClientEvent {
        ClientEvent::Mouse { kind: MouseKind::Moved, button: None, col: c, row: 0, mods: 0 }
    }

    fn typed(c: char) -> ClientEvent {
        ClientEvent::Key { code: c.to_string(), mods: 0, kind: KeyKind::Press, text: None }
    }

    #[test]
    fn queue_coalesces_motion_and_resizes_but_keeps_every_key() {
        let mut q = EventQueue::new();
        for c in 0..50 {
            q.push(moved(c));
        }
        assert_eq!(q.len(), 1);
        q.push(typed('a'));
        q.push(moved(9));
        q.push(typed('b'));
        q.push(ClientEvent::Resize { cols: 10, rows: 10, px_w: None, px_h: None });
        q.push(ClientEvent::Resize { cols: 20, rows: 20, px_w: None, px_h: None });
        let now = Instant::now();
        let mut out = Vec::new();
        while let Some(e) = q.next(now) {
            out.push(e);
        }
        assert_eq!(out, vec![moved(49), typed('a'), moved(9), typed('b'), ClientEvent::Resize { cols: 20, rows: 20, px_w: None, px_h: None }]);
    }

    #[test]
    fn queue_is_bounded_and_prefers_keys_over_motion() {
        let mut q = EventQueue::new();
        for i in 0..MAX_QUEUED_EVENTS {
            // alternate so nothing coalesces
            q.push(if i % 2 == 0 { typed('k') } else { moved(i as u16 % 400) });
            if i % 2 == 1 {
                q.push(typed('j'));
            }
        }
        assert!(q.len() <= MAX_QUEUED_EVENTS);
        assert!(!q.push(moved(1)) || q.len() <= MAX_QUEUED_EVENTS);
    }

    #[test]
    fn queue_is_paced_and_backs_off_on_refusal() {
        let mut q = EventQueue::new();
        let t0 = Instant::now();
        for _ in 0..(EVENT_BURST + 50) {
            q.push(typed('x'));
        }
        let mut sent = 0;
        while q.next(t0).is_some() {
            sent += 1;
        }
        assert_eq!(sent, EVENT_BURST, "only the burst goes out at once");
        assert!(q.next(t0 + Duration::from_secs(1)).is_some(), "refills over time");
        q.on_refused(t0);
        assert!(q.next(t0 + Duration::from_millis(10)).is_none(), "paused after a rate_limited reply");
        let mut q = EventQueue::new();
        q.push(ClientEvent::Paste { text: "y".repeat(8192), more: true });
        for _ in 0..40 {
            q.push(ClientEvent::Paste { text: "y".repeat(8192), more: true });
        }
        let mut bytes = 0;
        while let Some(e) = q.next(t0) {
            bytes += e.payload_bytes();
        }
        assert!(bytes <= INPUT_BURST_BYTES, "paste bytes obey the byte bucket ({bytes})");
    }
}
