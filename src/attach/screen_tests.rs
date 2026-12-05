//! Composed-screen (`@screen`) virtual pane: diff, title, layout, lag/resync/kick, bounds, and
//! the hub publish path. Pure session tests; the connection-level ones are in `v2_conn_tests`.

use std::sync::Arc;
use std::time::Duration;

use super::compose::SCREEN_PANE;
use super::diff::PaneFrame;
use super::hub::{AttachHub, Published};
use super::limits::*;
use super::msg::{HostMsg, Role};
use super::session::{AckError, ClientSession, HostFrames};
use super::wire_grid::{WireDelta, WireGrid};
use crate::vt::snapshot::GridSnapshot;
use crate::vt::VtParser;

const T0: Duration = Duration::ZERO;

fn published(screen: Option<PaneFrame>) -> Published {
    Published { frames: Arc::new(HostFrames::default()), screen: screen.map(Arc::new), surfaces: None, owner: None, size: None, ..Published::default() }
}

fn parser() -> VtParser {
    VtParser::new(6, 20, 50)
}

fn frame(p: &VtParser, title: &str) -> PaneFrame {
    PaneFrame::with_title(p.snapshot(), title)
}

fn kinds(m: &[HostMsg]) -> Vec<&'static str> {
    m.iter()
        .map(|m| match m {
            HostMsg::Layout { .. } => "layout",
            HostMsg::Snapshot { .. } => "snapshot",
            HostMsg::Delta { .. } => "delta",
            _ => "other",
        })
        .collect()
}

#[test]
fn screen_session_is_owed_nothing_until_a_screen_is_published() {
    let mut s = ClientSession::new_screen(Role::Rw);
    assert!(s.pump_published(&published(None), T0).msgs.is_empty());
}

#[test]
fn first_pump_is_layout_then_snapshot_of_pane_zero_with_title() {
    let mut p = parser();
    p.process(b"hello");
    let mut s = ClientSession::new_screen(Role::Rw);
    let pump = s.pump_published(&published(Some(frame(&p, "bilterm: main"))), T0);
    assert_eq!(kinds(&pump.msgs), ["layout", "snapshot"]);
    let HostMsg::Layout { body } = &pump.msgs[0] else { unreachable!() };
    let layout = super::layout::WireLayout::from_body(body).unwrap();
    assert_eq!((layout.panes.len(), layout.panes[0].id, layout.active), (1, SCREEN_PANE, SCREEN_PANE));
    assert_eq!((layout.panes[0].rows, layout.panes[0].cols, layout.panes[0].read_only), (6, 20, false));
    let HostMsg::Snapshot { pane, seq, body, .. } = &pump.msgs[1] else { unreachable!() };
    assert_eq!((*pane, *seq), (SCREEN_PANE, 1));
    assert_eq!(body["title"], "bilterm: main");
    let grid = WireGrid::from_body(body).unwrap();
    assert_eq!(grid.rows, 6);
    assert!(serde_json::to_string(body).unwrap().contains("hello"));
}

#[test]
fn ro_client_gets_a_read_only_layout() {
    let p = parser();
    let mut s = ClientSession::new_screen(Role::Ro);
    let pump = s.pump_published(&published(Some(frame(&p, "t"))), T0);
    let HostMsg::Layout { body } = &pump.msgs[0] else { panic!() };
    assert!(super::layout::WireLayout::from_body(body).unwrap().panes[0].read_only);
}

#[test]
fn rows_cursor_and_title_changes_become_deltas_and_idle_is_silent() {
    let mut p = parser();
    let mut s = ClientSession::new_screen(Role::Rw);
    s.pump_published(&published(Some(frame(&p, "a"))), T0);
    s.on_ack(SCREEN_PANE, 1).unwrap();
    assert!(s.pump_published(&published(Some(frame(&p, "a"))), T0).msgs.is_empty(), "identical frame sends nothing");

    p.process(b"x");
    let pump = s.pump_published(&published(Some(frame(&p, "a"))), T0);
    assert_eq!(kinds(&pump.msgs), ["delta"]);
    let HostMsg::Delta { pane, base_gen, seq, body, .. } = &pump.msgs[0] else { unreachable!() };
    assert_eq!((*pane, *seq), (SCREEN_PANE, 2));
    assert!(!body.contains_key("title"), "unchanged title is not resent");
    assert!(WireDelta::from_body(body).unwrap().rows.len() == 1);
    assert_eq!(*base_gen, 0);
    s.on_ack(SCREEN_PANE, 2).unwrap();

    // Title-only change: a delta with no rows, just the title.
    let pump = s.pump_published(&published(Some(frame(&p, "b"))), T0);
    assert_eq!(kinds(&pump.msgs), ["delta"]);
    let HostMsg::Delta { body, .. } = &pump.msgs[0] else { unreachable!() };
    assert_eq!(body["title"], "b");
    assert!(WireDelta::from_body(body).unwrap().rows.is_empty());
}

#[test]
fn resize_of_the_composed_screen_is_a_new_snapshot_and_layout() {
    let p = parser();
    let mut s = ClientSession::new_screen(Role::Rw);
    s.pump_published(&published(Some(frame(&p, "t"))), T0);
    s.on_ack(SCREEN_PANE, 1).unwrap();
    let big = VtParser::new(10, 30, 50);
    let pump = s.pump_published(&published(Some(frame(&big, "t"))), T0);
    assert_eq!(kinds(&pump.msgs), ["layout", "snapshot"]);
}

#[test]
fn title_is_clamped_on_a_char_boundary() {
    let f = PaneFrame::with_title(GridSnapshot::empty(2, 2), &"\u{1f600}".repeat(1000));
    let t = f.title().unwrap();
    assert!(t.len() <= super::layout::MAX_LAYOUT_TITLE_BYTES);
    assert!(t.chars().all(|c| c == '\u{1f600}'));
}

#[test]
fn real_panes_never_leak_into_a_screen_session_and_vice_versa() {
    let p = parser();
    let mut frames = HostFrames::default();
    frames.panes.insert(1, PaneFrame::new(p.snapshot()));
    let pubd = Published { frames: Arc::new(frames), screen: Some(Arc::new(frame(&p, "t"))), surfaces: None, owner: None, size: None, ..Published::default() };
    let mut screen = ClientSession::new_screen(Role::Rw);
    let m = screen.pump_published(&pubd, T0).msgs;
    assert!(m.iter().all(|m| !matches!(m, HostMsg::Snapshot { pane, .. } if *pane != SCREEN_PANE)));
    let mut normal = ClientSession::new(Role::Rw, None);
    let m = normal.pump_published(&pubd, T0).msgs;
    assert!(m.iter().any(|m| matches!(m, HostMsg::Snapshot { pane: 1, .. })));
    assert!(m.iter().all(|m| !matches!(m, HostMsg::Snapshot { pane: SCREEN_PANE, .. })));
}

#[test]
fn unacked_window_blocks_then_resyncs_then_kicks() {
    let mut p = parser();
    let mut s = ClientSession::new_screen(Role::Rw);
    let step = |s: &mut ClientSession, p: &mut VtParser, n: u32, now: Duration| {
        p.process(format!("{n}").as_bytes());
        s.pump_published(&published(Some(frame(p, "t"))), now)
    };
    for i in 0..MAX_UNACKED_FRAMES as u32 {
        assert!(!step(&mut s, &mut p, i, T0).msgs.is_empty(), "frame {i} within the window");
    }
    assert_eq!(s.inflight(SCREEN_PANE), MAX_UNACKED_FRAMES as u64);
    // Window full: nothing is queued, state keeps coalescing.
    for i in 0..50 {
        assert!(step(&mut s, &mut p, 100 + i, Duration::from_millis(10)).msgs.is_empty());
    }
    let lag_at = Duration::from_millis(10) + LAG_DEADLINE;
    let r = step(&mut s, &mut p, 200, lag_at);
    assert_eq!(r.resynced, vec![SCREEN_PANE]);
    assert!(!r.kick);
    // Ack frees the window; the very next frame is a full Snapshot (resync), not a delta.
    s.on_ack(SCREEN_PANE, MAX_UNACKED_FRAMES as u64).unwrap();
    let b = lag_at + Duration::from_millis(1);
    let r = step(&mut s, &mut p, 201, b);
    assert_eq!(kinds(&r.msgs), ["snapshot"]);
    // Blocked for good => kick.
    for i in 0..MAX_UNACKED_FRAMES as u32 {
        step(&mut s, &mut p, 300 + i, b);
    }
    let r = step(&mut s, &mut p, 400, b + Duration::from_millis(1));
    assert!(r.msgs.is_empty());
    let r = step(&mut s, &mut p, 401, b + KICK_DEADLINE + Duration::from_millis(2));
    assert!(r.kick);
}

#[test]
fn discard_unsent_forces_a_fresh_snapshot_without_waiting_for_lost_acks() {
    let mut p = parser();
    let mut s = ClientSession::new_screen(Role::Rw);
    for i in 0..MAX_UNACKED_FRAMES {
        p.process(format!("{i}").as_bytes());
        s.pump_published(&published(Some(frame(&p, "t"))), T0);
    }
    s.discard_unsent();
    assert_eq!(s.inflight(SCREEN_PANE), 0);
    let r = s.pump_published(&published(Some(frame(&p, "t"))), T0);
    assert_eq!(kinds(&r.msgs), ["layout", "snapshot"]);
}

#[test]
fn ack_for_an_unsent_screen_frame_is_rejected_and_unknown_pane_ignored() {
    let p = parser();
    let mut s = ClientSession::new_screen(Role::Rw);
    s.pump_published(&published(Some(frame(&p, "t"))), T0);
    assert_eq!(s.on_ack(SCREEN_PANE, 99), Err(AckError::FromFuture));
    assert_eq!(s.on_ack(7, 1), Err(AckError::UnknownPane));
}

#[test]
fn oversized_screens_are_never_shipped_and_state_is_o_rows() {
    let mut s = ClientSession::new_screen(Role::Rw);
    let huge = GridSnapshot::empty(MAX_ATTACH_ROWS + 1, 10);
    assert!(s.pump_published(&published(Some(PaneFrame::new(huge))), T0).msgs.iter().all(|m| !matches!(m, HostMsg::Snapshot { .. })));
    let max = VtParser::new(MAX_ATTACH_ROWS, MAX_ATTACH_COLS, 0);
    s.pump_published(&published(Some(frame(&max, "t"))), T0);
    assert!(s.state_bytes() < 64 * 1024, "state is hashes only: {}", s.state_bytes());
}

#[test]
fn hub_publish_screen_keeps_frames_and_publish_keeps_screen() {
    let hub = Arc::new(AttachHub::new());
    let joined = hub.join(1, Role::Rw, 80, 24).unwrap();
    let rx = joined.frames;
    let p = parser();
    hub.publish_screen(Some(frame(&p, "one")));
    assert_eq!(rx.borrow().screen.as_ref().unwrap().title(), Some("one"));
    let mut frames = HostFrames::default();
    frames.panes.insert(3, PaneFrame::new(p.snapshot()));
    hub.publish(frames);
    let cur = rx.borrow().clone();
    assert_eq!(cur.screen.as_ref().unwrap().title(), Some("one"), "publish keeps the screen");
    assert!(cur.frames.panes.contains_key(&3));
    hub.publish_screen(None);
    let cur = rx.borrow().clone();
    assert!(cur.screen.is_none());
    assert!(cur.frames.panes.contains_key(&3), "publish_screen keeps the frames");
}
