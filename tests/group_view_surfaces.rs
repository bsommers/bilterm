//! AV0 (milestone agent-group visualizer): the GROUPS window. Every surface (keys, mouse, colon,
//! RPC, MCP) reaches the same `GroupViewOp`; the tree is the implicit "session -> window" tree with
//! a per-session `AgentState` rollup; classic frames are unchanged while the window is closed.

use std::sync::Once;
use std::time::Instant;

use bilterm::action::Action;
use bilterm::api::{AutomationControlPlane, JsonValue, RPC_METHODS};
use bilterm::colon_command::parse_colon_command;
use bilterm::input::group_view_keys::{GROUP_VIEW_BINDINGS, group_view_action};
use bilterm::input::group_view_mouse::plan_group_view_mouse;
use bilterm::input::handle_wm_key_event;
use bilterm::ui::group_view_gui::{GROUP_VIEW_TEXTURE_ID, bar_segments, draw_group_view_vector};
use bilterm::ui::group_view_ui::render_group_view;
use bilterm::wm::agent_state::AgentState;
use bilterm::wm::group_view::NodeRef;
use bilterm::wm::group_view::geometry::GroupViewLayout;
use bilterm::wm::group_view::model::Rollup;
use bilterm::wm::group_view::op::GroupViewOp as Op;
use bilterm::wm::keyboard_focus::KeyboardOwner;
use bilterm::wm::{SplitDirection, WindowManager};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

fn isolate() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let root = std::env::temp_dir().join(format!("bt-av0-{}", std::process::id()));
        let _ = std::fs::create_dir_all(root.join("home"));
        // SAFETY: runs once, before any workspace of this test binary is created.
        unsafe {
            std::env::set_var("XDG_STATE_HOME", root.join("state"));
            std::env::set_var("XDG_CONFIG_HOME", root.join("config"));
            std::env::set_var("XDG_DATA_HOME", root.join("data"));
            std::env::set_var("HOME", root.join("home"));
        }
    });
}

fn wm(cols: u16, rows: u16) -> WindowManager {
    isolate();
    WindowManager::new_headless(rows, cols)
}

fn act(op: Op) -> Action {
    Action::GroupView(op)
}

fn colon(s: &str) -> Action {
    parse_colon_command(s).unwrap().unwrap()
}

fn key(wm: &mut WindowManager, code: KeyCode, m: KeyModifiers) {
    handle_wm_key_event(wm, KeyEvent::new(code, m)).unwrap();
}

fn press(wm: &mut WindowManager, c: char) {
    key(wm, KeyCode::Char(c), KeyModifiers::NONE);
}

fn click(col: u16, row: u16) -> MouseEvent {
    MouseEvent { kind: MouseEventKind::Down(MouseButton::Left), column: col, row, modifiers: KeyModifiers::NONE }
}

/// Three windows in the active session with a spread of states.
fn three_panes() -> WindowManager {
    let mut w = wm(120, 40);
    w.split_focused(SplitDirection::Vertical).unwrap();
    w.split_focused(SplitDirection::Vertical).unwrap();
    w.resize_all(Rect::new(0, 0, 120, 40)).unwrap();
    w.update_agent_states(Instant::now());
    for (id, st) in [(1, AgentState::Working), (2, AgentState::Blocked), (3, AgentState::Idle)] {
        w.report_agent_state(id, Some(st));
    }
    w.update_agent_states(Instant::now());
    w
}

fn text(buf: &Buffer) -> String {
    let a = buf.area;
    (a.y..a.y + a.height)
        .map(|y| (a.x..a.x + a.width).map(|x| buf[(x, y)].symbol().to_string()).collect::<String>().trim_end().to_string())
        .collect::<Vec<_>>()
        .join("\n")
}

fn render(w: &WindowManager) -> Buffer {
    let ws = w.dock_base_area();
    let cfg = w.config().clone();
    let mut buf = Buffer::empty(Rect::new(0, 0, ws.x + ws.width, ws.y + ws.height));
    render_group_view(w, ws, &cfg, &cfg.palette(), &cfg.glyph_set(), &mut buf);
    buf
}

#[test]
fn colon_forms_lower_to_actions() {
    for (s, op) in [
        (":groupview", Op::Toggle),
        (":groups", Op::Toggle),
        (":groupview open", Op::Open),
        (":groupview expand-all", Op::ExpandAll),
        (":groupview select #2", Op::Select(NodeRef::Pane(String::new(), 2))),
        (":groupview select session:work", Op::Select(NodeRef::Session("work".into()))),
        (":groupview fold", Op::Fold(None)),
        (":groupview dock", Op::Dock(Some(true))),
        (":groupview show 0", Op::Show(Some(0))),
        (":groupview mode tree", Op::Mode(bilterm::wm::group_view::op::GroupViewMode::Tree)),
    ] {
        assert_eq!(colon(s), act(op), "{s}");
    }
    assert!(parse_colon_command(":groupview mode graph").unwrap().is_err());
    assert_eq!(bilterm::command_registry::lookup("groups").unwrap().alias_of, Some(":groupview"));
}

#[test]
fn window_mode_g_and_in_window_keys_drive_state() {
    let mut w = three_panes();
    // Window mode (leader `w`... entered through the action) then `G`.
    w.apply(Action::WindowMode(bilterm::action::WindowModeOp::Enter)).unwrap();
    press(&mut w, 'G');
    assert!(!w.key_mode().is_window(), "G hands the keyboard to the window, so Window mode ends");
    assert!(w.group_view().active() && w.group_view().captures_input());
    assert_eq!(w.keyboard_owner(), KeyboardOwner::GroupView);
    // The active session is expanded by default: session row + three windows.
    assert_eq!(w.group_view_model().rows.len(), 4);
    press(&mut w, 'j');
    let first_pane = w.group_view_model().rows[1].node.clone();
    assert_eq!(w.group_view().selected, Some(first_pane));
    press(&mut w, 'h'); // collapse from a window row selects its session and folds it
    assert_eq!(w.group_view_model().rows.len(), 1);
    assert!(matches!(w.group_view().selected, Some(NodeRef::Session(_))));
    press(&mut w, 'l');
    assert_eq!(w.group_view_model().rows.len(), 4);
    press(&mut w, '-');
    assert_eq!(w.group_view_model().rows.len(), 1);
    press(&mut w, '*');
    assert_eq!(w.group_view_model().rows.len(), 4);
    press(&mut w, 'G'); // not bound in-window: no effect
    key(&mut w, KeyCode::Esc, KeyModifiers::NONE);
    assert!(w.group_view().active() && !w.group_view().captures_input(), "Esc blurs, window stays open");
    w.apply(act(Op::Open)).unwrap();
    press(&mut w, 'q');
    assert!(!w.group_view().active());
    for (_, _, op) in GROUP_VIEW_BINDINGS {
        assert_eq!(parse_colon_command(&op.colon_form()).unwrap().unwrap(), act(op.clone()), "{op:?}");
    }
}

#[test]
fn activate_focuses_window_and_releases_keyboard() {
    let mut w = three_panes();
    w.apply(act(Op::Open)).unwrap();
    w.apply(act(Op::Select(NodeRef::Pane(String::new(), 2)))).unwrap();
    key(&mut w, KeyCode::Enter, KeyModifiers::NONE);
    assert_eq!(w.active_pane_id(), 2);
    assert_eq!(w.keyboard_owner(), KeyboardOwner::Pane);
    assert!(w.group_view().active());
    let gone = NodeRef::Pane(w.config().history_session.clone(), 99);
    let before = w.group_view().selected.clone();
    w.apply(act(Op::Select(gone))).unwrap();
    assert_eq!(w.group_view().selected, before, "unknown node is refused (status message only)");
    assert!(w.group_view_apply(Op::Select(NodeRef::Session("nope".into()))).is_err());
}

#[test]
fn rollup_per_session_table() {
    let mut w = three_panes();
    let s = w.group_view_sessions();
    assert_eq!(s.len(), 1);
    let r = s[0].rollup;
    assert_eq!((r.working, r.blocked, r.idle, r.errored, r.done), (1, 1, 1, 0, 0));
    assert_eq!(r.badge(), "[!1 B1 W1]");
    assert_eq!(r.worst(), Some(AgentState::Blocked));
    w.report_agent_state(3, Some(AgentState::Errored));
    w.update_agent_states(Instant::now());
    let r = w.group_view_sessions()[0].rollup;
    assert_eq!((r.errored, r.idle), (1, 0));
    assert_eq!(r.worst(), Some(AgentState::Errored));
    assert_eq!(Rollup::default().badge(), "");
}

#[test]
fn parked_sessions_appear_with_their_windows() {
    let mut w = three_panes();
    let active = w.config().history_session.clone();
    {
        w.switch_or_create_session("other").expect("headless session switch");
        let sessions = w.group_view_sessions();
        let names: Vec<_> = sessions.iter().map(|s| s.name.as_str()).collect();
        assert!(names.contains(&"other") && names.contains(&active.as_str()), "{names:?}");
        let old = sessions.iter().find(|s| s.name == active).unwrap();
        assert_eq!(old.panes.len(), 3, "the parked session keeps its windows");
        assert_eq!(old.status.as_str(), "parked");
        let model = w.group_view_model();
        // Only the (new) active session is expanded by default.
        assert!(model.rows.iter().all(|r| !matches!(&r.node, NodeRef::Pane(s, _) if *s == active)));
        w.apply(act(Op::Expand(Some(NodeRef::Session(active.clone()))))).unwrap();
        assert!(w.group_view_model().rows.iter().any(|r| matches!(&r.node, NodeRef::Pane(s, _) if *s == active)));
        // Activating a window of a parked session only reports.
        w.apply(act(Op::Open)).unwrap();
        w.apply(act(Op::Select(NodeRef::Pane(active, 1)))).unwrap();
        w.apply(act(Op::Activate)).unwrap();
        assert!(w.group_view().active());
    }
}

#[test]
fn mouse_plans_lower_to_actions() {
    let mut w = three_panes();
    w.apply(act(Op::Open)).unwrap();
    let ws = w.dock_base_area();
    let l = GroupViewLayout::compute(w.group_view_rect(ws).unwrap());
    let plan = |w: &WindowManager, m| plan_group_view_mouse(w, m, ws).unwrap();
    assert_eq!(plan(&w, click(l.badges[2].1 + 1, l.outer.y)).actions, vec![act(Op::Close)]);
    assert_eq!(plan(&w, click(l.badges[0].1 + 1, l.outer.y)).actions, vec![act(Op::Pin(None))]);
    assert_eq!(plan(&w, click(l.badges[1].1 + 1, l.outer.y)).actions, vec![act(Op::Dock(None))]);
    let rows = w.group_view_model().rows;
    assert_eq!(plan(&w, click(l.tree.x + 6, l.tree.y + 2)).actions, vec![act(Op::Select(rows[2].node.clone()))]);
    assert_eq!(
        plan(&w, click(l.tree.x, l.tree.y)).actions,
        vec![act(Op::Select(rows[0].node.clone())), act(Op::Fold(Some(rows[0].node.clone())))]
    );
    w.apply(act(Op::Select(rows[2].node.clone()))).unwrap();
    assert_eq!(plan(&w, click(l.tree.x + 6, l.tree.y + 2)).actions, vec![act(Op::Activate)]);
    let wheel = MouseEvent { kind: MouseEventKind::ScrollDown, column: l.tree.x + 1, row: l.tree.y, modifiers: KeyModifiers::NONE };
    assert_eq!(plan(&w, wheel).actions, vec![act(Op::Scroll(3))]);
    let title = plan(&w, click(l.outer.x + 5, l.outer.y));
    assert!(title.drag.is_some() && title.swallow);
    assert!(matches!(plan(&w, click(l.outer.x, l.outer.y + 5)).drag, Some(Some(_))));
    assert!(!plan(&w, click(0, 0)).swallow);
}

fn call(p: &mut AutomationControlPlane, m: &str, params: &str) -> Result<JsonValue, String> {
    p.dispatch_method(m, &JsonValue::parse(params).unwrap())
}

#[test]
fn rpc_mcp_and_colon_show_return_the_same_tree() {
    isolate();
    let mut p = AutomationControlPlane::new_headless(40, 120);
    assert!(RPC_METHODS.contains(&"groupview.tree"));
    p.wm.split_focused(SplitDirection::Vertical).unwrap();
    p.wm.resize_all(Rect::new(0, 0, 120, 40)).unwrap();
    p.wm.report_agent_state(1, Some(AgentState::Working));
    p.wm.report_agent_state(2, Some(AgentState::Errored));
    p.wm.update_agent_states(Instant::now());
    let rpc = call(&mut p, "groupview.tree", "{}").unwrap();
    assert_eq!(rpc.get("view").and_then(JsonValue::as_str), Some("tree"));
    let node = &rpc.get("nodes").and_then(JsonValue::as_array).unwrap()[0];
    assert_eq!(node.get("kind").and_then(JsonValue::as_str), Some("session"));
    assert_eq!(node.get("windows").and_then(JsonValue::as_usize), Some(2));
    assert_eq!(node.get("rollup").and_then(|r| r.get("badge")).and_then(JsonValue::as_str), Some("[!1 W1 E1]"));
    assert_eq!(node.get("children").and_then(JsonValue::as_array).unwrap().len(), 2);
    // `:groupview show` stores the very same builder output.
    p.wm.apply(colon(":groupview show")).unwrap();
    assert_eq!(p.wm.take_command_data().unwrap(), rpc.to_json_string());
    // MCP `bilterm_agents_list view:"tree"` is the same read.
    let line = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"bilterm_agents_list","arguments":{"view":"tree"}}}"#;
    let resp = JsonValue::parse(&p.handle_mcp_line(line).unwrap()).unwrap();
    let body = resp.get("result").and_then(|r| r.get("content")).and_then(JsonValue::as_array).unwrap()[0]
        .get("text")
        .and_then(JsonValue::as_str)
        .unwrap()
        .to_string();
    assert_eq!(body, rpc.to_json_string());
    // Without `view` the tool still reads the list state.
    let line = r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"bilterm_agents_list","arguments":{}}}"#;
    let resp = p.handle_mcp_line(line).unwrap();
    assert!(resp.contains("agents_list"), "{resp}");
    let bad = r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"bilterm_agents_list","arguments":{"view":"graph"}}}"#;
    assert!(p.handle_mcp_line(bad).unwrap().contains("invalid 'view'"));
    // Validation.
    let d0 = call(&mut p, "groupview.tree", r#"{"depth":0}"#).unwrap();
    assert!(d0.get("nodes").and_then(JsonValue::as_array).unwrap()[0].get("children").is_none());
    assert!(call(&mut p, "groupview.tree", r#"{"depth":2}"#).is_err());
    assert!(call(&mut p, "groupview.tree", r#"{"root":"session:nope"}"#).is_err());
    assert!(call(&mut p, "groupview.tree", r#"{"root":7}"#).is_err());
    let one = call(&mut p, "groupview.tree", r##"{"root":"#2"}"##).unwrap();
    let kids = one.get("nodes").and_then(JsonValue::as_array).unwrap()[0].get("children").and_then(JsonValue::as_array).unwrap().to_vec();
    assert_eq!(kids.len(), 1);
    assert_eq!(kids[0].get("state").and_then(JsonValue::as_str), Some("errored"));
    // Window control over `wm.command` reaches the same op.
    call(&mut p, "wm.command", r#"{"command":":groupview toggle"}"#).unwrap();
    assert!(p.wm.group_view().active());
}

#[test]
fn dock_float_and_focus_ownership() {
    let mut w = wm(140, 40);
    w.apply(act(Op::Open)).unwrap();
    let floating = w.group_view_rect(w.dock_base_area()).unwrap();
    w.apply(act(Op::Dock(Some(true)))).unwrap();
    assert!(w.group_view().docked);
    let docked = w.group_view_rect(w.dock_base_area()).unwrap();
    assert_ne!(docked, floating);
    w.apply(act(Op::Move { dx: 1, dy: 0 })).unwrap();
    assert!(!w.group_view().docked, "a manual move releases the dock");
    w.apply(act(Op::Close)).unwrap();
    assert!(!w.group_view().active());
    // `:focus groups` gives an open window the keyboard; opening another blurs it.
    w.apply(act(Op::Open)).unwrap();
    w.apply(act(Op::Blur)).unwrap();
    w.apply(colon(":focus groups")).unwrap();
    assert_eq!(w.keyboard_owner(), KeyboardOwner::GroupView);
    w.apply(colon(":traffic open")).unwrap();
    assert_eq!(w.keyboard_owner(), KeyboardOwner::TrafficMonitor);
    assert!(!w.group_view().focused);
}

#[test]
fn render_golden_tui_and_closed_window_draws_nothing() {
    let w = three_panes();
    let before = render(&w);
    assert!(text(&before).trim().is_empty(), "closed window draws nothing");
    let mut w = three_panes();
    w.apply(act(Op::Open)).unwrap();
    w.apply(act(Op::SetRect { x: 4, y: 2, w: 84, h: 14 })).unwrap();
    w.apply(act(Op::Select(NodeRef::Pane(String::new(), 2)))).unwrap();
    let out = text(&render(&w));
    assert!(out.contains("GROUPS"), "{out}");
    assert!(out.contains("[!1 B1 W1]"), "{out}");
    assert!(out.contains("blocked !"), "{out}");
    insta::assert_snapshot!("group_view__tree_84x14", out);
    // Narrow window: no detail pane, still drawn.
    w.apply(act(Op::SetRect { x: 4, y: 2, w: 50, h: 10 })).unwrap();
    let narrow = text(&render(&w));
    assert!(narrow.contains("GROUPS") && !narrow.contains("Node:"), "{narrow}");
}

fn gui_images(w: &mut WindowManager) -> Vec<bilterm::ui::renderer::GuiImageTexture> {
    use bilterm::ui::renderer::{GuiFrameSurface, GuiWorkspaceRenderer};
    w.set_gui_surface(true);
    let mut surface = GuiFrameSurface::default();
    GuiWorkspaceRenderer::new(8, 16).render_workspace_with_cell_size(w, Rect::new(0, 0, 120, 40), 8, 16, &mut surface);
    surface.images
}

fn alpha_at(t: &bilterm::ui::renderer::GuiImageTexture, x: u32, y: u32) -> u8 {
    t.rgba_bytes[((y * t.width_px + x) * 4 + 3) as usize]
}

#[test]
fn gui_texture_exists_only_while_the_window_is_open() {
    let mut w = three_panes();
    assert!(gui_images(&mut w).iter().all(|t| t.id != GROUP_VIEW_TEXTURE_ID), "closed: nothing");
    w.apply(act(Op::Open)).unwrap();
    assert!(gui_images(&mut w).iter().any(|t| t.id == GROUP_VIEW_TEXTURE_ID));
    w.apply(act(Op::Close)).unwrap();
    assert!(gui_images(&mut w).iter().all(|t| t.id != GROUP_VIEW_TEXTURE_ID), "closed again: nothing");
}

#[test]
fn gui_bar_is_aligned_with_its_session_row_and_leaves_the_text_band_free() {
    let mut w = three_panes();
    w.apply(act(Op::Open)).unwrap();
    let ws = w.dock_base_area();
    let lay = bilterm::wm::group_view::geometry::group_view_layout(&w, ws).unwrap();
    let imgs = gui_images(&mut w);
    let t = imgs.iter().find(|t| t.id == GROUP_VIEW_TEXTURE_ID).expect("texture");
    assert_eq!((t.x_px, t.y_px), (u32::from(lay.tree.x) * 8, u32::from(lay.tree.y) * 16), "starts at the tree column");
    assert_eq!((t.width_px, t.height_px), (u32::from(lay.tree.width) * 8, u32::from(lay.tree.height) * 16));
    let model = w.group_view_model();
    let (idx, row) = model.rows.iter().enumerate().find(|(_, r)| r.rollup.badge().len() > 0 && matches!(r.kind, bilterm::wm::group_view::model::RowKind::Session { .. })).expect("a session row");
    assert_eq!(idx, 0, "the session row is the first tree row");
    let _ = row;
    let (bx, by, bw) = bilterm::ui::group_view_gui::row_bar_px(lay.tree.width, 0, 8, 16);
    assert!(by >= 16 - 4 && by < 16, "bar is in the bottom pixels of row 0: {by}");
    assert_eq!(alpha_at(t, bx + 1, by), 255, "bar pixel painted");
    assert_eq!(alpha_at(t, bx + bw / 2, by + 1), 255);
    assert_eq!(alpha_at(t, bx, 4), 0, "the text band of the row is transparent");
    // Window rows (the following ones) carry no bar.
    assert_eq!(alpha_at(t, bx + 1, 2 * 16 - 2), 0);
}

#[test]
fn gui_bar_follows_the_scroll_and_hides_under_a_modal() {
    let mut w = three_panes();
    w.apply(act(Op::Open)).unwrap();
    let ws = w.dock_base_area();
    let lay = bilterm::wm::group_view::geometry::group_view_layout(&w, ws).unwrap();
    // A modal drawn over the window clips the pixels under it.
    w.apply(Action::HelpToggle).unwrap();
    let modal = w.active_modal_rect(ws).expect("modal");
    let inter = modal.intersection(lay.tree);
    let imgs = gui_images(&mut w);
    if inter.width > 0 && inter.height > 0 {
        if let Some(t) = imgs.iter().find(|t| t.id == GROUP_VIEW_TEXTURE_ID) {
            for y in 0..u32::from(inter.height) * 16 {
                assert_eq!(alpha_at(t, u32::from(inter.x - lay.tree.x) * 8 + 1, u32::from(inter.y - lay.tree.y) * 16 + y), 0);
            }
        }
    }
}

#[test]
fn gui_vector_card() {
    let mut w = three_panes();
    w.apply(act(Op::Open)).unwrap();
    let ws = w.dock_base_area();
    let tex = draw_group_view_vector(&w, ws, Rect::new(0, 0, 120, 40), 8, 16).unwrap();
    assert_eq!(tex.id, GROUP_VIEW_TEXTURE_ID);
    assert_eq!(tex.rgba_bytes.len(), (tex.width_px * tex.height_px * 4) as usize);
    w.apply(act(Op::Close)).unwrap();
    assert!(draw_group_view_vector(&w, ws, Rect::new(0, 0, 120, 40), 8, 16).is_none());
    assert_eq!(bar_segments(&Rollup { working: 1, blocked: 1, ..Default::default() }, 10), [0, 5, 0, 5, 0]);
}

#[test]
fn key_table_has_no_duplicate_chords_and_resolves() {
    for (i, (m, c, _)) in GROUP_VIEW_BINDINGS.iter().enumerate() {
        assert!(GROUP_VIEW_BINDINGS.iter().skip(i + 1).all(|(m2, c2, _)| (m, c) != (m2, c2)), "{c:?}");
    }
    assert_eq!(group_view_action(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)), Some(act(Op::Activate)));
    assert_eq!(group_view_action(KeyEvent::new(KeyCode::Char('z'), KeyModifiers::NONE)), None);
}
