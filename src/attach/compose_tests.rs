//! Bounds and fuzz-style decode tests for the v2 `Event`/`ClientInfo`/`Env` payloads. Deterministic
//! (xorshift PRNG); nothing here may panic or allocate beyond the caps in `limits`.

use super::compose::*;
use super::frame::*;
use super::limits::*;
use super::msg::*;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

fn key(code: &str) -> ClientEvent {
    ClientEvent::Key { code: code.into(), mods: 0, kind: KeyKind::Press, text: None }
}

fn decode(msg: &ClientMsg) -> Result<ClientMsg, MsgError> {
    let bytes = msg.encode().unwrap();
    let (f, _) = decode_one(&bytes, MAX_CLIENT_FRAME_BYTES).unwrap().unwrap();
    ClientMsg::decode(&f)
}

#[test]
fn key_codes() {
    for ok in ["a", "Z", "é", "中", " ", "enter", "esc", "pageup", "f1", "f12", "f24", "null"] {
        assert!(key(ok).validate().is_ok(), "{ok}");
    }
    for bad in ["", "f0", "f25", "f+1", "ff1", "Enter", "ab", "\u{0}", "\n", &"x".repeat(MAX_KEY_STRING_BYTES + 1)] {
        assert!(key(bad).validate().is_err(), "{bad:?}");
    }
}

#[test]
fn key_mods_and_text_bounds() {
    let k = |mods, text: Option<String>| ClientEvent::Key { code: "a".into(), mods, kind: KeyKind::Press, text };
    assert!(k(MOD_SHIFT | MOD_CTRL | MOD_ALT | MOD_SUPER | MOD_HYPER | MOD_META, None).validate().is_ok());
    assert!(k(64, None).validate().is_err());
    assert!(k(0, Some("x".repeat(MAX_KEY_STRING_BYTES))).validate().is_ok());
    assert!(k(0, Some("x".repeat(MAX_KEY_STRING_BYTES + 1))).validate().is_err());
}

#[test]
fn mouse_coordinates_are_bounded() {
    let m = |col, row| ClientEvent::Mouse { kind: MouseKind::Moved, button: None, col, row, mods: 0 };
    assert!(m(0, 0).validate().is_ok());
    assert!(m(MAX_ATTACH_COLS - 1, MAX_ATTACH_ROWS - 1).validate().is_ok());
    assert!(m(MAX_ATTACH_COLS, 0).validate().is_err());
    assert!(m(0, MAX_ATTACH_ROWS).validate().is_err());
    assert!(m(u16::MAX, u16::MAX).validate().is_err());
}

#[test]
fn paste_and_resize_bounds() {
    let p = |n| ClientEvent::Paste { text: "x".repeat(n), more: false };
    assert!(p(MAX_PASTE_CHUNK_BYTES).validate().is_ok());
    assert!(p(MAX_PASTE_CHUNK_BYTES + 1).validate().is_err());
    let r = |c, r, w| ClientEvent::Resize { cols: c, rows: r, px_w: w, px_h: None };
    assert!(r(500, 200, Some(MAX_ATTACH_PIXELS)).validate().is_ok());
    assert!(r(0, 10, None).validate().is_err());
    assert!(r(501, 10, None).validate().is_err());
    assert!(r(10, 201, None).validate().is_err());
    assert!(r(10, 10, Some(MAX_ATTACH_PIXELS + 1)).validate().is_err());
}

/// The worst case a validated paste can encode to (every byte a control char escaped as
/// `\u00XX`) must still fit one client frame, or a legal event would kill the connection.
#[test]
fn worst_case_paste_fits_a_client_frame() {
    let msg = ClientMsg::Event { ev: ClientEvent::Paste { text: "\u{1}".repeat(MAX_PASTE_CHUNK_BYTES), more: true } };
    let bytes = msg.encode().expect("fits MAX_CLIENT_FRAME_BYTES");
    assert!(bytes.len() < MAX_CLIENT_FRAME_BYTES);
    assert_eq!(decode(&msg).unwrap(), msg);
}

#[test]
fn env_allowlist() {
    for ok in ["DISPLAY", "WAYLAND_DISPLAY", "SSH_AUTH_SOCK", "TERM_PROGRAM", "COLORTERM", "XDG_RUNTIME_DIR", "XDG_SESSION_TYPE"] {
        assert!(env_name_allowed(ok), "{ok}");
    }
    for bad in ["", "PATH", "LD_PRELOAD", "HOME", "SHELL", "display", "XDG_", "XDGX", "XDG_a", "DISPLAY=x", "BILTERM_SOCKET", "NODE_OPTIONS"] {
        assert!(!env_name_allowed(bad), "{bad}");
    }
    assert!(!env_name_allowed(&format!("XDG_{}", "A".repeat(MAX_ENV_NAME_BYTES))));
}

#[test]
fn env_value_and_count_bounds() {
    let v = |n: &str, val: &str| (n.to_string(), val.to_string());
    assert!(validate_env(&[]).is_ok());
    assert!(validate_env(&[v("DISPLAY", &"x".repeat(MAX_ENV_VALUE_BYTES))]).is_ok());
    assert!(validate_env(&[v("DISPLAY", &"x".repeat(MAX_ENV_VALUE_BYTES + 1))]).is_err());
    assert!(validate_env(&[v("DISPLAY", "a\0b")]).is_err());
    assert!(validate_env(&[v("DISPLAY", "a\nb")]).is_err());
    assert!(validate_env(&[v("DISPLAY", ":0"), v("DISPLAY", ":1")]).is_err(), "duplicates");
    assert!(validate_env(&[v("PATH", "/bin")]).is_err());
    let many: Vec<_> = (0..MAX_ENV_VARS).map(|i| v(&format!("XDG_V{i}"), "x")).collect();
    assert!(validate_env(&many).is_ok());
    let too_many: Vec<_> = (0..=MAX_ENV_VARS).map(|i| v(&format!("XDG_V{i}"), "x")).collect();
    assert!(validate_env(&too_many).is_err());
}

#[test]
fn client_info_bounds_and_key_env() {
    let mut i = ClientInfo {
        os: InfoOs::Macos, surface: InfoSurface::Tui, kitty_kb: true, inside_tmux: true, cell_px_w: 9, cell_px_h: 18,
        color_depth: ColorDepth::Ansi256, graphics: vec!["sixel".into()], browsers: vec![],
    };
    assert!(i.validate().is_ok());
    let env = i.key_env().unwrap();
    assert!((env.kitty_kb, env.inside_tmux) == (true, true));
    i.cell_px_w = 5000;
    assert!(i.validate().is_err());
    i.cell_px_w = 9;
    i.graphics = vec!["x".into(); MAX_INFO_GRAPHICS + 1];
    assert!(i.validate().is_err());
    i.graphics = vec!["x".repeat(MAX_INFO_STRING_BYTES + 1)];
    assert!(i.validate().is_err());
    i.graphics.clear();
    i.os = InfoOs::Other;
    assert!(i.key_env().is_none());
}

#[test]
fn unknown_enum_values_from_newer_peers_decode_as_other() {
    let j = br#"{"t":"client_info","info":{"os":"haiku","surface":"vr","color_depth":"hdr10"}}"#;
    let f = Frame { proto_version: 2, type_code: MsgType::ClientInfo as u8, flags: 0, payload: j.to_vec() };
    match ClientMsg::decode(&f).unwrap() {
        ClientMsg::ClientInfo { info } => {
            assert_eq!((info.os, info.surface, info.color_depth), (InfoOs::Other, InfoSurface::Other, ColorDepth::Unknown));
        }
        m => panic!("{m:?}"),
    }
}

#[test]
fn oversize_collections_are_rejected_before_use() {
    let vars: Vec<(String, String)> = (0..2000).map(|i| (format!("XDG_{i}"), "x".into())).collect();
    let bytes = ClientMsg::Env { vars }.encode();
    // Either too big for a client frame, or rejected by validation; never accepted.
    if let Ok(b) = bytes {
        let (f, _) = decode_one(&b, MAX_CLIENT_FRAME_BYTES).unwrap().unwrap();
        assert!(ClientMsg::decode(&f).is_err());
    }
    let info = ClientMsg::ClientInfo {
        info: ClientInfo {
            os: InfoOs::Linux, surface: InfoSurface::Tui, kitty_kb: false, inside_tmux: false, cell_px_w: 0, cell_px_h: 0,
            color_depth: ColorDepth::Mono, graphics: vec!["g".into(); 5000], browsers: vec![],
        },
    };
    assert!(decode(&info).is_err());
}

fn valid_frames() -> Vec<Vec<u8>> {
    vec![
        ClientMsg::Event { ev: key("enter") }.encode().unwrap(),
        ClientMsg::Event { ev: ClientEvent::Mouse { kind: MouseKind::Drag, button: Some(MouseButton::Right), col: 3, row: 4, mods: 1 } }.encode().unwrap(),
        ClientMsg::Event { ev: ClientEvent::Paste { text: "hello \u{1f600}".into(), more: true } }.encode().unwrap(),
        ClientMsg::Event { ev: ClientEvent::Resize { cols: 80, rows: 24, px_w: None, px_h: None } }.encode().unwrap(),
        ClientMsg::Env { vars: vec![("DISPLAY".into(), ":0".into())] }.encode().unwrap(),
        ClientMsg::Hello { proto_min: 1, proto_max: 2, client_kind: ClientKind::Gui, client_name: "c".into(), caps: vec!["compose".into()] }
            .encode()
            .unwrap(),
    ]
}

/// Mutated and truncated frames: decoding may fail, must never panic, and whatever decodes
/// successfully must pass its own validation (re-validate) and re-encode.
#[test]
fn fuzz_mutated_frames_never_panic_and_accepted_means_valid() {
    let mut rng = Rng(0xdead_beef_cafe_f00d);
    let seeds = valid_frames();
    let mut accepted = 0;
    for round in 0..4000 {
        let mut b = seeds[round % seeds.len()].clone();
        for _ in 0..(1 + rng.below(6)) {
            match rng.below(4) {
                0 => {
                    let i = rng.below(b.len() as u64) as usize;
                    b[i] = rng.next() as u8;
                }
                1 => {
                    let i = rng.below(b.len() as u64) as usize;
                    b.truncate(i.max(1));
                }
                2 => b.push(rng.next() as u8),
                _ => {
                    let i = rng.below(b.len() as u64) as usize;
                    b.insert(i, b"{}[]\"\\:,0-9"[rng.below(11) as usize]);
                }
            }
        }
        let mut r = FrameReader::new(Direction::ClientToHost);
        let Ok(frames) = r.push_all(&b) else { continue };
        for f in frames {
            if let Ok(m) = ClientMsg::decode(&f) {
                accepted += 1;
                m.validate().expect("accepted messages are valid");
                m.encode().expect("accepted messages re-encode");
            }
        }
    }
    assert!(accepted > 0, "the fuzzer should still hit some valid messages");
}

/// Structured garbage in the `ev` object: wrong types, huge numbers, deep nesting, giant strings.
#[test]
fn fuzz_event_payload_shapes() {
    let cases: Vec<String> = vec![
        r#"{"t":"event"}"#.into(),
        r#"{"t":"event","ev":null}"#.into(),
        r#"{"t":"event","ev":{"k":"nope"}}"#.into(),
        r#"{"t":"event","ev":{"k":"key"}}"#.into(),
        r#"{"t":"event","ev":{"k":"key","code":5}}"#.into(),
        r#"{"t":"event","ev":{"k":"key","code":"a","mods":300}}"#.into(),
        r#"{"t":"event","ev":{"k":"key","code":"a","mods":-1}}"#.into(),
        r#"{"t":"event","ev":{"k":"mouse","kind":"down","col":70000,"row":1}}"#.into(),
        r#"{"t":"event","ev":{"k":"mouse","kind":"down","col":1e3,"row":1}}"#.into(),
        r#"{"t":"event","ev":{"k":"resize","cols":18446744073709551615,"rows":1}}"#.into(),
        r#"{"t":"event","ev":{"k":"resize","cols":80,"rows":24,"px_w":-5}}"#.into(),
        r#"{"t":"env","vars":"DISPLAY"}"#.into(),
        r#"{"t":"env","vars":[["DISPLAY"]]}"#.into(),
        r#"{"t":"env","vars":[["DISPLAY",1]]}"#.into(),
        r#"{"t":"env","vars":[[[[[[[[[[["x"]]]]]]]]]]]}"#.into(),
        format!(r#"{{"t":"event","ev":{{"k":"paste","text":"{}"}}}}"#, "a".repeat(MAX_PASTE_CHUNK_BYTES + 1)),
        format!(r#"{{"t":"env","vars":[["DISPLAY","{}"]]}}"#, "a".repeat(MAX_ENV_VALUE_BYTES + 1)),
        format!(r#"{{"t":"event","ev":{{"k":"key","code":"{}"}}}}"#, "a".repeat(MAX_CLIENT_FRAME_BYTES - 100)),
        "[".repeat(10_000),
    ];
    for c in cases {
        for ty in [MsgType::Event, MsgType::Env, MsgType::ClientInfo] {
            let f = Frame { proto_version: 2, type_code: ty as u8, flags: 0, payload: c.clone().into_bytes() };
            assert!(ClientMsg::decode(&f).is_err(), "{ty:?} {}", &c[..c.len().min(60)]);
        }
    }
}

/// A host-side flood of random bytes into a reader never buffers beyond the client frame cap.
#[test]
fn fuzz_random_stream_stays_bounded() {
    let mut rng = Rng(42);
    for _ in 0..200 {
        let mut r = FrameReader::new(Direction::ClientToHost);
        let mut data = Vec::new();
        if rng.below(2) == 0 {
            data.extend_from_slice(&valid_frames()[rng.below(6) as usize]);
        }
        for _ in 0..rng.below(2000) {
            data.push(rng.next() as u8);
        }
        let _ = r.push_all(&data);
        assert!(r.buffered() <= HEADER_LEN + MAX_CLIENT_FRAME_BYTES);
    }
}
