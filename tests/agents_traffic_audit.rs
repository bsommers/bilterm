//! Agent traffic monitor audit: attribution of every producer (agent mail, RPC / MCP / CLI writes,
//! broadcast), mailbox-name node labels, label collisions, legend and empty states, edge fade, HUD
//! arcs, snapshots of the graph with 2, 5 and 12 agents at several sizes, and a load test.

use std::time::{Duration, Instant};

use bilterm::action::Action;
use bilterm::colon_command::parse_colon_command;
use bilterm::api::{AutomationControlPlane, JsonValue};
use bilterm::ui::WorkspaceWidget;
use bilterm::ui::graph_raster::{EMPTY_HINT_LONG, label_cells, node_dot_cell};
use bilterm::wm::agents_geometry::AgentsHit;
use bilterm::wm::agents_hud_cmd::HudOp;
use bilterm::wm::agents_window::NodeKey;
use bilterm::wm::traffic::{TrafficEndpoint as E, TrafficKind as K};
use bilterm::wm::{SplitDirection, WindowManager};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::widgets::Widget;

const NAMES: [&str; 12] = [
    "alice", "bob", "carol", "dave", "erin", "frank", "grace", "heidi", "ivan", "judy", "mallory", "niaj",
];

/// `n` panes (ids 1..=n) in a workspace of `cols` x `rows`.
fn panes(n: usize, cols: u16, rows: u16) -> (WindowManager, Rect) {
    let mut wm = WindowManager::new_headless(rows, cols);
    let big = Rect::new(0, 0, 240, 80);
    wm.resize_all(big).unwrap();
    for i in 1..n {
        let dir = if i % 2 == 1 { SplitDirection::Vertical } else { SplitDirection::Horizontal };
        if wm.split_focused(dir).is_err() {
            wm.apply(Action::ArrangeGrid).unwrap();
            wm.split_focused(dir).expect("split after arrange");
        }
    }
    let area = Rect::new(0, 0, cols, rows);
    let _ = wm.resize_all(area);
    let mut ids = wm.panes().keys().copied().collect::<Vec<_>>();
    ids.sort_unstable();
    assert_eq!(ids.len(), n, "fixture pane count");
    (wm, area)
}

/// `n` agents: every pane named, then a ring of messages plus a few cross links and a broadcast.
fn agents(n: usize, cols: u16, rows: u16) -> (WindowManager, Rect) {
    let (mut wm, area) = panes(n, cols, rows);
    let mut ids = wm.panes().keys().copied().collect::<Vec<_>>();
    ids.sort_unstable();
    for (i, id) in ids.iter().enumerate() {
        wm.agent_mail_mut().register_name(*id, NAMES[i]).unwrap();
    }
    let now = Instant::now();
    for (i, id) in ids.iter().enumerate() {
        let to = ids[(i + 1) % ids.len()];
        if to != *id {
            wm.record_traffic_with(E::Pane(*id), E::Pane(to), K::Message, "status?", false, now);
        }
    }
    if n >= 5 {
        wm.record_traffic_with(E::Pane(ids[0]), E::Pane(ids[n / 2]), K::Message, "plan", false, now);
    }
    wm.record_traffic_with(E::Api, E::Pane(ids[0]), K::Exec, "make test", false, now);
    wm.record_traffic_with(E::User, E::Pane(ids[n - 1]), K::Broadcast, "ls", false, now);
    wm.open_agents_window(None);
    (wm, area)
}

fn run_colon(wm: &mut WindowManager, cmd: &str) {
    let parsed = parse_colon_command(cmd).expect("colon command").expect("parses");
    wm.apply(parsed).expect("applies");
}

fn render(wm: &WindowManager, area: Rect) -> Buffer {
    let mut buf = Buffer::empty(area);
    WorkspaceWidget::new(wm).render(area, &mut buf);
    buf
}

fn window_text(wm: &WindowManager, area: Rect) -> String {
    let buf = render(wm, area);
    let rect = wm.agents_window_rect(area).expect("window rect");
    (rect.y..rect.y + rect.height)
        .map(|y| {
            (rect.x..rect.x + rect.width)
                .map(|x| buf[(x, y)].symbol().to_string())
                .collect::<String>()
                .trim_end()
                .to_string()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn graph_rect(wm: &WindowManager, area: Rect) -> Rect {
    wm.agents_pane_rects(area).expect("pane rects").graph
}

// ---- labels: mailbox name with id fallback ----

#[test]
fn labels_use_mailbox_name_and_fall_back_to_id() {
    let (mut wm, area) = panes(3, 120, 40);
    wm.agent_mail_mut().register_name(1, "alice").unwrap();
    wm.agent_mail_mut().register_name(2, "bob").unwrap();
    let now = Instant::now();
    wm.record_traffic_with(E::Pane(1), E::Pane(2), K::Message, "hi bob", false, now);
    wm.record_traffic_with(E::Pane(2), E::Pane(3), K::Message, "hi three", false, now);
    let scene = wm.agents_graph_scene();
    let label = |id| scene.nodes.iter().find(|n| n.key == NodeKey::pane(id)).unwrap().label.clone();
    assert_eq!(label(1), "alice");
    assert_eq!(label(2), "bob");
    assert_eq!(label(3), "shell-3", "a pane without an explicit name shows its default name");
    let lines = wm.snoop_lines();
    assert_eq!((lines[0].from_label.as_str(), lines[0].to_label.as_str()), ("alice", "bob"));
    assert_eq!((lines[1].from_label.as_str(), lines[1].to_label.as_str()), ("bob", "shell-3"));

    assert_eq!(wm.resolve_snoop_node("alice"), Some(NodeKey::pane(1)));
    assert_eq!(wm.resolve_snoop_node("#1"), Some(NodeKey::pane(1)), "the id still resolves");
    wm.open_agents_window(None);
    let text = window_text(&wm, area);
    assert!(text.contains("alice") && text.contains("bob") && text.contains("shell-3"), "{text}");
    assert!(text.contains("alice→bob message: hi bob"), "{text}");
}

#[test]
fn closed_pane_node_stays_and_is_marked_closed() {
    let (mut wm, _) = panes(3, 120, 40);
    wm.record_traffic_with(E::Pane(1), E::Pane(3), K::Message, "x", false, Instant::now());
    assert!(wm.remove_pane(3));
    let scene = wm.agents_graph_scene();
    let node = scene.nodes.iter().find(|n| n.key == NodeKey::pane(3)).expect("spoken pair keeps node");
    assert!(node.closed);
    assert!(!scene.nodes.iter().find(|n| n.key == NodeKey::pane(1)).unwrap().closed);
    assert_eq!(scene.edges.len(), 1);
}

// ---- end-to-end attribution through the automation dispatcher (RPC, MCP and CLI share it) ----

fn named_plane() -> AutomationControlPlane {
    let mut plane = AutomationControlPlane::new_headless(30, 120);
    plane.wm.apply(Action::SplitVertical).unwrap();
    plane.wm.apply(Action::SplitHorizontal).unwrap();
    plane.wm.set_agent_messaging_enabled(true);
    for (id, name) in [(1, "alice"), (2, "bob")] {
        plane
            .dispatch_method(
                "agent.name",
                &JsonValue::obj([("pane_id", JsonValue::Number(id)), ("name", JsonValue::String(name.into()))]),
            )
            .expect("agent.name");
    }
    plane
}

fn str_param(k: &str, v: &str) -> (String, JsonValue) {
    (k.to_string(), JsonValue::String(v.to_string()))
}

#[test]
fn e2e_every_producer_is_attributed_to_its_origin_and_pane() {
    let mut plane = named_plane();
    plane
        .dispatch_method(
            "agent.send",
            &JsonValue::obj([str_param("from", "alice"), str_param("to", "bob"), str_param("body", "review pls")]),
        )
        .expect("agent.send");
    plane
        .dispatch_method(
            "pane.exec",
            &JsonValue::obj([
                ("pane_id".to_string(), JsonValue::Number(3)),
                ("from_pane".to_string(), JsonValue::Number(2)),
                str_param("command", "cargo test"),
            ]),
        )
        .expect("pane.exec");
    plane
        .dispatch_method("pane.exec", &JsonValue::obj([("pane_id".to_string(), JsonValue::Number(1)), str_param("command", "ls")]))
        .expect("pane.exec without from_pane");
    let active = plane.wm.active_pane_id();
    plane
        .dispatch_method(
            "pane.send_keys",
            &JsonValue::obj([("from_pane".to_string(), JsonValue::Number(1)), str_param("keys", "a b")]),
        )
        .expect("pane.send_keys");
    plane
        .dispatch_method(
            "pane.send",
            &JsonValue::obj([
                ("pane_id".to_string(), JsonValue::Number(2)),
                ("from_pane".to_string(), JsonValue::Number(3)),
                str_param("text", "y"),
            ]),
        )
        .expect("pane.send");

    let got: Vec<(E, E, K)> = plane.wm.traffic().iter().map(|e| (e.from.clone(), e.to.clone(), e.kind)).collect();
    assert_eq!(
        got,
        vec![
            (E::Pane(1), E::Pane(2), K::Message),
            (E::Pane(2), E::Pane(3), K::Exec),
            (E::Api, E::Pane(1), K::Exec),
            (E::Pane(1), E::Pane(active), K::Keys),
            (E::Pane(3), E::Pane(2), K::Keys),
        ],
        "producer attribution"
    );

    // Graph: named nodes, one edge per pair, the newest events active.
    let scene = plane.wm.agents_graph_scene();
    let label = |k: &str| scene.nodes.iter().find(|n| n.key.as_str() == k).map(|n| n.label.clone());
    assert_eq!(label("pane:1").as_deref(), Some("alice"));
    assert_eq!(label("pane:2").as_deref(), Some("bob"));
    assert_eq!(label("pane:3").as_deref(), Some("shell-3"));
    assert_eq!(label("api").as_deref(), Some("api"));
    let edge = |a: &str, b: &str| {
        scene.edges.iter().find(|e| (e.from.as_str(), e.to.as_str()) == (a, b) || (e.from.as_str(), e.to.as_str()) == (b, a))
    };
    assert_eq!(edge("pane:1", "pane:2").map(|e| e.count), Some(1 + usize::from(active == 2)));
    assert_eq!(edge("pane:2", "pane:3").map(|e| e.count), Some(2));
    assert!(edge("api", "pane:1").is_some());
    assert!(scene.edges.iter().all(|e| e.brightness > 0.35 && e.brightness < 1.0), "fresh edges are lit");
}

#[test]
fn rejected_writes_record_nothing() {
    let mut plane = named_plane();
    let before = plane.wm.traffic().latest_seq();
    let err = plane.dispatch_method(
        "pane.send_keys",
        &JsonValue::obj([("from_pane".to_string(), JsonValue::Number(99)), str_param("keys", "a")]),
    );
    assert!(err.is_err(), "unknown from_pane is refused");
    let err = plane.dispatch_method(
        "agent.send",
        &JsonValue::obj([str_param("from", "alice"), str_param("to", "ghost"), str_param("body", "x")]),
    );
    assert!(err.is_err());
    assert_eq!(plane.wm.traffic().latest_seq(), before);
}

// ---- layout: labels never overlap each other or another node's dot ----

fn assert_labels_clean(wm: &WindowManager, area: Rect, what: &str) {
    let rect = graph_rect(wm, area);
    let scene = wm.agents_graph_scene();
    let cells = label_cells(&scene, rect);
    let mut spans: Vec<(u16, u16, u16)> = Vec::new();
    for (i, c) in cells.iter().enumerate() {
        let Some((x, y, text)) = c else { continue };
        let w = unicode_width::UnicodeWidthStr::width(text.as_str()) as u16;
        assert!(x + w <= rect.width && *y < rect.height, "{what}: label {text} outside the graph");
        for &(sx, sw, sy) in &spans {
            assert!(sy != *y || x + w < sx || *x > sx + sw, "{what}: labels overlap on row {y}");
        }
        for (j, node) in scene.nodes.iter().enumerate() {
            let (dx, dy) = node_dot_cell(node, rect);
            assert!(j == i || dy != *y || dx < *x || dx >= x + w, "{what}: label {text} hides a node dot");
        }
        spans.push((*x, w, *y));
    }
    let sel = scene.nodes.iter().position(|n| n.selected);
    if let Some(s) = sel {
        assert!(cells[s].is_some(), "{what}: the selected node's label always shows");
    }
}

#[test]
fn labels_do_not_collide_at_any_size() {
    for n in [2, 5, 12] {
        for (cols, rows) in [(40, 12), (60, 20), (80, 24), (100, 30), (160, 48), (220, 70)] {
            let (mut wm, area) = agents(n, cols, rows);
            assert_labels_clean(&wm, area, &format!("{n} agents {cols}x{rows}"));
            assert!(wm.agents_select_node(&NodeKey::pane(n)));
            assert_labels_clean(&wm, area, &format!("{n} agents {cols}x{rows} selected"));
        }
    }
}

#[test]
fn every_shown_label_hit_tests_to_its_node() {
    let (wm, area) = agents(12, 160, 48);
    let rect = graph_rect(&wm, area);
    let scene = wm.agents_graph_scene();
    let mut shown = 0;
    for (node, cell) in scene.nodes.iter().zip(label_cells(&scene, rect)) {
        let Some((x, y, _)) = cell else { continue };
        shown += 1;
        assert_eq!(wm.agents_hit(area, rect.x + x, rect.y + y), AgentsHit::Node(node.key.clone()), "{}", node.label);
    }
    assert!(shown >= 12, "most labels fit a 160x48 window ({shown})");
}

#[test]
fn renders_without_panic_from_tiny_to_huge() {
    for n in [1, 2, 5, 12] {
        let (mut wm, _) = agents(n, 240, 80);
        for (cols, rows) in [(20, 6), (30, 10), (31, 11), (40, 12), (45, 14), (80, 24), (133, 41), (300, 100)] {
            let area = Rect::new(0, 0, cols, rows);
            let _ = wm.resize_all(area);
            let _ = render(&wm, area);
        }
        run_colon(&mut wm, ":agents max");
        let _ = render(&wm, Rect::new(0, 0, 50, 12));
    }
}

// ---- legend and empty states ----

#[test]
fn legend_row_shows_when_room_and_hides_when_small() {
    let (wm, area) = agents(2, 120, 40);
    let rects = wm.agents_pane_rects(area).unwrap();
    assert_eq!(rects.legend.height, 1);
    assert_eq!(rects.legend.y, rects.graph.y + rects.graph.height);
    let text = window_text(&wm, area);
    assert!(text.contains("working") && text.contains("blocked") && text.contains("errored"), "{text}");
    assert_eq!(wm.agents_hit(area, rects.legend.x + 1, rects.legend.y), AgentsHit::Graph);

    let (wm, area) = agents(2, 30, 10);
    let rects = wm.agents_pane_rects(area).unwrap();
    assert_eq!(rects.legend.height, 0, "no legend in the smallest (30x10) workspace");
}

#[test]
fn empty_state_explains_itself() {
    let (mut wm, area) = panes(2, 120, 40);
    wm.open_agents_window(None);
    let text = window_text(&wm, area);
    assert!(text.contains(EMPTY_HINT_LONG), "graph empty hint\n{text}");
    assert!(text.contains("no agent traffic yet:"), "conversation empty hint\n{text}");
    wm.record_traffic_with(E::Pane(1), E::Pane(2), K::Message, "hello", false, Instant::now());
    let text = window_text(&wm, area);
    assert!(!text.contains(EMPTY_HINT_LONG) && !text.contains("no agent traffic yet:"), "{text}");
    run_colon(&mut wm, ":agents filter text zzz");
    assert!(window_text(&wm, area).contains("no line matches the filters"));
}

// ---- edge fade ----

#[test]
fn edge_fades_to_floor_and_a_final_frame_is_requested() {
    let (mut wm, _) = panes(2, 120, 40);
    wm.config_mut().agents_window.edge_fade_secs = 5;
    wm.open_agents_window(None);
    let t0 = Instant::now();
    wm.record_traffic_with(E::Pane(1), E::Pane(2), K::Message, "x", false, t0);
    let hot = wm.agents_graph_scene_at(t0).edges[0].brightness;
    let cold = wm.agents_graph_scene_at(t0 + Duration::from_secs(5)).edges[0].brightness;
    let later = wm.agents_graph_scene_at(t0 + Duration::from_secs(3600)).edges[0].brightness;
    assert!(hot > cold && cold == later && cold > 0.0, "{hot} {cold} {later}");

    assert!(wm.tick_agent_ui(t0), "new event redraws");
    assert!(wm.tick_agent_ui(t0 + Duration::from_millis(4_100)), "fading edge redraws");
    assert!(wm.tick_agent_ui(t0 + Duration::from_millis(5_200)), "one redraw after the fade window settles the edge");
    assert!(!wm.tick_agent_ui(t0 + Duration::from_millis(7_000)), "no redraw once settled");
}

// ---- HUD arcs ----

#[test]
fn hud_arcs_keep_newest_pairs_and_skip_self_and_closed() {
    let (mut wm, _) = panes(3, 120, 40);
    let now = Instant::now();
    wm.record_traffic_with(E::Pane(1), E::Pane(1), K::Keys, "self", false, now);
    wm.record_traffic_with(E::Pane(1), E::Pane(3), K::Message, "to closed", false, now);
    // 20 synthetic pairs between live panes 1 and 2 would collapse; use distinct (a,b) with a
    // stale closed pane so only the newest live pairs remain.
    wm.record_traffic_with(E::Pane(2), E::Pane(1), K::Message, "old", false, now);
    wm.record_traffic_with(E::Pane(1), E::Pane(2), K::Message, "new", false, now);
    assert!(wm.remove_pane(3));
    wm.agents_hud_apply(&HudOp::Open).unwrap();
    assert_eq!(wm.agents_hud().hud().arcs(), &[(1, 2), (2, 1)], "newest first, no self or closed arcs");
}

// ---- snapshots: 2, 5 and 12 agents ----

#[test]
fn snapshot_graph_2_agents_100x30() {
    let (wm, area) = agents(2, 100, 30);
    insta::assert_snapshot!("graph_2_agents_100x30", window_text(&wm, area));
}

#[test]
fn snapshot_graph_5_agents_60x20() {
    let (wm, area) = agents(5, 60, 20);
    insta::assert_snapshot!("graph_5_agents_60x20", window_text(&wm, area));
}

#[test]
fn snapshot_graph_5_agents_100x30() {
    let (wm, area) = agents(5, 100, 30);
    insta::assert_snapshot!("graph_5_agents_100x30", window_text(&wm, area));
}

#[test]
fn snapshot_graph_12_agents_100x30() {
    let (wm, area) = agents(12, 100, 30);
    insta::assert_snapshot!("graph_12_agents_100x30", window_text(&wm, area));
}

#[test]
fn snapshot_graph_12_agents_200x60() {
    let (wm, area) = agents(12, 200, 60);
    insta::assert_snapshot!("graph_12_agents_200x60", window_text(&wm, area));
}

#[test]
fn snapshot_graph_empty_80x24() {
    let (mut wm, area) = panes(2, 80, 24);
    wm.open_agents_window(None);
    insta::assert_snapshot!("graph_empty_80x24", window_text(&wm, area));
}

// ---- load: high-rate output and traffic do not stall rendering ----

#[test]
fn load_high_rate_output_and_traffic_keep_frames_fast() {
    let (mut wm, area) = agents(12, 200, 60);
    let mut ids = wm.panes().keys().copied().collect::<Vec<_>>();
    ids.sort_unstable();
    let chunk: Vec<u8> = (0..64 * 1024).map(|i| if i % 97 == 96 { b'\n' } else { b'a' + (i % 26) as u8 }).collect();
    let mut worst = Duration::ZERO;
    let start = Instant::now();
    for round in 0..40u32 {
        let now = Instant::now();
        for (i, id) in ids.iter().enumerate() {
            wm.pane_mut(*id).unwrap().process_pty_output(&chunk);
            for k in 0..25usize {
                let to = ids[(i + k + 1) % ids.len()];
                wm.record_traffic_with(E::Pane(*id), E::Pane(to), K::Message, "status update", false, now);
            }
        }
        let _ = wm.tick_agent_ui(now);
        let t = Instant::now();
        let buf = render(&wm, area);
        let took = t.elapsed();
        worst = worst.max(took);
        if round == 39 {
            let text: String = buf.content().iter().map(|c| c.symbol()).collect();
            assert!(text.contains("AGENT TRAFFIC"));
        }
    }
    assert_eq!(wm.traffic().len(), 512, "ring stays bounded");
    assert!(wm.traffic().topology().len() <= 256, "topology stays bounded");
    // Generous bounds for unoptimised test builds on a loaded machine: a stalled renderer (layout
    // recomputed per event, quadratic snoop scans) blows through these by orders of magnitude.
    assert!(worst < Duration::from_millis(400), "worst frame {worst:?}");
    assert!(start.elapsed() < Duration::from_secs(60), "total {:?}", start.elapsed());
}
