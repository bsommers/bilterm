//! Phase 64 audit: TRAFFIC MONITOR window regressions (badge alignment, tiny workspaces, drill
//! history, runtime toggles vs config, tmux-local attribution) and snapshots at three sizes.

use bilterm::action::Action;
use bilterm::traffic::{ChannelCounters, F_CLASSIFY, GroupKey, Locality, Origin, Role, TrafficTap};
use bilterm::tmux::TmuxControlSubprocess;
use bilterm::ui::traffic_monitor_ui::render_traffic_monitor;
use bilterm::wm::WindowManager;
use bilterm::wm::traffic_monitor::{TrafficMonitorOp as Op, TrafficQuery};
use bilterm::wm::traffic_monitor_geometry::{TrafficBadge, TrafficHit, TrafficLayout};
use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

fn wm(cols: u16, rows: u16) -> WindowManager {
    WindowManager::new_headless(rows, cols)
}

fn apply(wm: &mut WindowManager, op: Op) {
    wm.apply(Action::TrafficMonitor(op)).unwrap();
}

/// Deterministic mixed traffic: three panes, a tmux link, a web client and RPC (6 connections).
fn feed(wm: &mut WindowManager) -> Vec<TrafficTap> {
    let m = wm.traffic_meter();
    wm.traffic_tick(0);
    let ch = |o: Origin, p: Option<usize>, r: Role, l: &str| m.open_channel(o, l, p, r);
    let taps = vec![
        ch(Origin::LocalPty, Some(1), Role::Both, "local"),
        ch(Origin::Ssh { host: "prod-db".into(), port: 22 }, Some(2), Role::Both, "prod-db"),
        ch(Origin::Ssh { host: "web-1".into(), port: 2222 }, Some(3), Role::Both, "web-1"),
        ch(Origin::TmuxLink { dest: "bastion".into(), session: "work".into() }, None, Role::Wire, "bastion"),
        ch(Origin::Ws { client: "web-1".into() }, None, Role::Wire, "web-1"),
        ch(Origin::RpcUnix, None, Role::Wire, "rpc"),
    ];
    for s in 0..8u64 {
        taps[0].rx(1000 + 100 * s as usize);
        taps[0].tx(50);
        taps[1].rx(20_000);
        taps[1].tx(400);
        taps[2].rx(5_000);
        taps[3].rx(9000);
        taps[4].tx(6000);
        taps[5].tx(800);
        wm.traffic_tick((s + 1) * 1000);
    }
    taps
}

fn render(wm: &WindowManager, ws: Rect) -> Buffer {
    let cfg = wm.config().clone();
    let mut buf = Buffer::empty(Rect::new(0, 0, ws.x + ws.width, ws.y + ws.height));
    render_traffic_monitor(wm, ws, &cfg, &cfg.palette(), &cfg.glyph_set(), &mut buf);
    buf
}

fn text(buf: &Buffer) -> String {
    let a = buf.area;
    (a.y..a.y + a.height)
        .map(|y| (a.x..a.x + a.width).map(|x| buf[(x, y)].symbol().to_string()).collect::<String>().trim_end().to_string())
        .collect::<Vec<_>>()
        .join("\n")
}

fn opened(cols: u16, rows: u16, traffic: bool) -> (WindowManager, Rect) {
    let mut w = wm(cols, rows);
    if traffic {
        let _ = feed(&mut w);
    }
    apply(&mut w, Op::Open);
    let ws = w.dock_base_area();
    (w, ws)
}

#[test]
fn snapshot_40x12() {
    let (w, ws) = opened(40, 12, true);
    insta::assert_snapshot!("traffic_audit_40x12", text(&render(&w, ws)));
}

#[test]
fn snapshot_200x60() {
    let (w, ws) = opened(200, 60, true);
    insta::assert_snapshot!("traffic_audit_200x60", text(&render(&w, ws)));
}

#[test]
fn snapshot_empty_state_80x24() {
    let (w, ws) = opened(80, 24, false);
    insta::assert_snapshot!("traffic_audit_empty_80x24", text(&render(&w, ws)));
}

#[test]
fn title_badges_cover_the_frame_controls_exactly() {
    let (w, ws) = opened(120, 40, true);
    let buf = render(&w, ws);
    let l = TrafficLayout::compute(w.traffic_monitor_rect(ws).unwrap());
    let o = l.outer;
    let top: String = (o.x..o.x + o.width).map(|x| buf[(x, o.y)].symbol().to_string()).collect();
    let tail: String = top.chars().rev().take(11).collect::<Vec<_>>().into_iter().rev().collect();
    assert!(tail.starts_with("[o][□][×]"), "stray frame brackets around the badges: {tail:?}");
    for (b, x) in &l.badges {
        let want = match b {
            TrafficBadge::Pin => "[o]",
            TrafficBadge::Dock => "[□]",
            TrafficBadge::Close => "[×]",
        };
        let got: String = (*x..*x + 3).map(|c| buf[(c, o.y)].symbol().to_string()).collect();
        assert_eq!(got, want);
        for c in *x..*x + 3 {
            assert_eq!(w.traffic_monitor_hit(ws, c, o.y), TrafficHit::Badge(*b));
        }
    }
}

#[test]
fn tiny_workspace_draws_nothing_and_swallows_no_clicks() {
    let (w, ws) = opened(20, 6, true);
    assert!(w.traffic_monitor().active());
    let empty = Buffer::empty(render(&w, ws).area);
    assert_eq!(render(&w, ws), empty);
    for y in ws.y..ws.y + ws.height {
        for x in ws.x..ws.x + ws.width {
            assert_eq!(w.traffic_monitor_hit(ws, x, y), TrafficHit::Outside, "({x},{y})");
        }
    }
    let click = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: ws.x + 2,
        row: ws.y + 2,
        modifiers: KeyModifiers::NONE,
    };
    let plan = bilterm::input::traffic_monitor::plan_traffic_monitor_mouse(&w, click, ws).unwrap();
    assert!(!plan.swallow && plan.pass_through, "invisible window must not eat the click");
}

#[test]
fn small_and_large_sizes_render_inside_the_frame() {
    for (c, r) in [(40u16, 12u16), (52, 9), (60, 14), (200, 60)] {
        let (w, ws) = opened(c, r, true);
        let buf = render(&w, ws);
        let Some(o) = w.traffic_monitor_rect(ws) else { panic!("{c}x{r}") };
        // Nothing outside the window rect (plus its drop-shadow margin) is touched.
        for y in 0..buf.area.height {
            for x in 0..buf.area.width {
                let inside = x >= o.x && x < o.x + o.width + 2 && y >= o.y && y < o.y + o.height + 1;
                if !inside {
                    assert_eq!(buf[(x, y)].symbol(), " ", "{c}x{r}: drew outside at ({x},{y})");
                }
            }
        }
        if o.height < bilterm::wm::traffic_monitor_geometry::MIN_RENDER_H {
            assert_eq!(buf, Buffer::empty(buf.area), "{c}x{r}: too short to draw");
            continue;
        }
        let l = TrafficLayout::compute(o);
        assert!(l.footer_y < o.y + o.height - 1, "{c}x{r}: footer on the border");
        assert!(l.detail_y < l.footer_y && l.rows_y + l.rows_h <= l.detail_y);
    }
}

#[test]
fn drill_from_locality_and_back_restores_the_locality_filter() {
    let (mut w, _) = opened(120, 40, true);
    apply(&mut w, Op::GroupBy(GroupKey::Locality));
    apply(&mut w, Op::SelectRow(0));
    apply(&mut w, Op::Drill);
    assert_eq!(w.traffic_monitor().group, GroupKey::Connection);
    assert!(w.traffic_monitor().filter.locality.is_some());
    apply(&mut w, Op::DrillUp);
    assert_eq!(w.traffic_monitor().group, GroupKey::Locality);
    assert_eq!(w.traffic_monitor().filter.locality, None, "up must restore the unfiltered view");
    // A locality chosen before drilling is restored too.
    apply(&mut w, Op::Locality(Some(Locality::Network)));
    apply(&mut w, Op::GroupBy(GroupKey::Origin));
    apply(&mut w, Op::Drill);
    apply(&mut w, Op::DrillUp);
    assert_eq!(w.traffic_monitor().filter.locality, Some(Locality::Network));
}

#[test]
fn snapshot_json_reports_live_enabled_state() {
    let (mut w, _) = opened(120, 40, true);
    let q = TrafficQuery::default();
    assert!(w.traffic_group_json(&q).contains("\"enabled\":true"));
    apply(&mut w, Op::Enable(Some(false)));
    assert!(w.traffic_group_json(&q).contains("\"enabled\":false"));
    assert!(text(&render(&w, w.dock_base_area())).contains("TRAFFIC MONITOR OFF"));
}

#[test]
fn oia_toggle_does_not_clobber_runtime_enable_or_open_window_classify() {
    let (mut w, _) = opened(120, 40, true);
    apply(&mut w, Op::Enable(Some(false)));
    apply(&mut w, Op::Oia(Some(true)));
    w.traffic_tick(100_000);
    w.traffic_tick(101_000);
    assert!(!w.traffic_meter().enabled(), "runtime disable survives a config write");
    let probe = w.traffic_meter().open_channel(Origin::Mcp, "probe", None, Role::Wire);
    assert_ne!(probe.flags() & F_CLASSIFY, 0, "the open window keeps escape classification on");
}

#[test]
fn dock_and_filter_focus_open_the_window_properly() {
    for op in [Op::Dock(Some(true)), Op::FilterFocus(true)] {
        let mut w = wm(160, 40);
        apply(&mut w, op.clone());
        assert!(w.traffic_monitor().active(), "{op:?}");
        let probe = w.traffic_meter().open_channel(Origin::Mcp, "probe", None, Role::Wire);
        assert_ne!(probe.flags() & F_CLASSIFY, 0, "{op:?}: ESC% is live while open");
    }
}

#[test]
fn wheel_scroll_keeps_the_selection_on_screen() {
    let (mut w, _) = opened(120, 40, true);
    apply(&mut w, Op::SetRect { x: 0, y: 0, w: 84, h: 12 }); // 4 visible rows
    assert!(w.traffic_rows().rows.len() >= 6);
    apply(&mut w, Op::SelectRow(5));
    assert_eq!(w.traffic_monitor().scroll, 2);
    apply(&mut w, Op::Scroll(-2));
    let st = w.traffic_monitor();
    assert_eq!(st.scroll, 0);
    assert!(st.selected <= 3, "selected {} left below the view", st.selected);
}

#[test]
fn local_tmux_cc_payload_is_attributed_to_tmux_local() {
    let mut w = wm(80, 24);
    let (cmd_tx, _cmd_rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    let (line_tx, line_rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    let mut control = TmuxControlSubprocess::from_channels("work", cmd_tx, line_rx);
    let wire = ChannelCounters::new();
    control.traffic = Some(wire.clone());
    w.attach_tmux_control(control);
    for l in ["%session-changed $1 work", "%layout-change @2 b25d,80x24,0,0,4", "%output %4 hello"] {
        line_tx.send(l.to_string()).unwrap();
    }
    w.poll_all_ptys();
    w.traffic_tick(1_000_000);
    w.traffic_tick(1_001_000);
    let snap = w.traffic_snapshot(100);
    let payload = snap
        .channels
        .iter()
        .find(|c| c.meta.role == Role::Payload && c.meta.pane.is_some())
        .expect("payload channel of the tmux pane");
    assert_eq!(payload.meta.origin, Origin::TmuxLocal);
    assert!(payload.reading.rx_bytes > 0);
    assert!(snap.channels.iter().any(|c| c.meta.channel_id == wire.id() && c.meta.origin == Origin::TmuxLocal));
}

#[test]
fn many_channels_group_and_render_without_panic() {
    let (mut w, ws) = opened(200, 60, true);
    let m = w.traffic_meter();
    let taps: Vec<_> = (0..300).map(|i| m.open_channel(Origin::Http, &format!("h{i}"), None, Role::Wire)).collect();
    for (i, t) in taps.iter().enumerate() {
        t.rx(i + 1);
        t.tx(1);
    }
    w.traffic_tick(20_000);
    let snap = w.traffic_snapshot(500);
    assert!(snap.channels.len() <= bilterm::traffic::MAX_CHANNELS);
    assert!(snap.dropped_channels > 0);
    apply(&mut w, Op::GroupBy(GroupKey::Origin));
    let rows = w.traffic_rows().rows;
    let rx = |k: &str| rows.iter().find(|r| r.key == k).map_or(0, |r| r.rx_total);
    assert!(rx("overflow") > 0, "overflowed bytes get their own row, not a real origin's");
    assert_eq!(rx("http") + rx("overflow"), (1..=300u64).sum::<u64>(), "every byte counted once");
    assert_eq!(rx("local"), 1000 * 8 + 100 * 28, "local origin holds only the local pane");
    apply(&mut w, Op::Last);
    let out = text(&render(&w, ws));
    assert!(out.contains("TRAFFIC MONITOR"));
}
