//! Thin-client PR 1: `HostView::compose` must be cell-for-cell identical to the in-process TUI
//! render (`WorkspaceWidget` + PUA sanitize, as `app.rs` draws) for the main screen scenarios,
//! and cheap enough to run on every host tick.

use std::sync::Mutex;
use std::time::Instant;

use bilterm::colon_command::Action;
use bilterm::ui::{WorkspaceWidget, buffer_to_snapshot_string};
use bilterm::wm::agents_hud_cmd::HudOp;
use bilterm::wm::{SplitDirection, WindowManager, WorkspaceLayoutMode};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::widgets::Widget;

static ENV_LOCK: Mutex<()> = Mutex::new(());

fn with_temp_xdg<T>(f: impl FnOnce() -> T) -> T {
    let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("bilterm-compose-parity-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // SAFETY-equivalent: serialized by ENV_LOCK; every test in this file goes through here.
    unsafe {
        std::env::set_var("XDG_CONFIG_HOME", &dir);
        std::env::set_var("XDG_STATE_HOME", &dir);
    }
    let out = f();
    let _ = std::fs::remove_dir_all(&dir);
    out
}

const COLS: u16 = 100;
const ROWS: u16 = 32;

/// Two titled panes in a fresh headless workspace, sized like the in-process draw does.
fn fixture() -> WindowManager {
    let mut wm = WindowManager::new_headless(ROWS, COLS);
    wm.set_tui_cell_grid_mode(true);
    wm.pane_mut(1).unwrap().process_pty_output(b"\x1b]2;alpha\x07ALPHA_OUT\r\n");
    let p2 = wm.split_focused(SplitDirection::Vertical).unwrap();
    wm.pane_mut(p2).unwrap().process_pty_output(b"\x1b]2;beta\x07BETA_OUT\r\n");
    wm.resize_all(Rect::new(0, 0, COLS, ROWS)).unwrap();
    wm
}

/// What `App::run`'s draw closure paints.
fn direct(wm: &WindowManager) -> Buffer {
    let area = Rect::new(0, 0, COLS, ROWS);
    let mut buf = Buffer::empty(area);
    WorkspaceWidget::new(wm).render(area, &mut buf);
    bilterm::ui::gui_font::geometric::sanitize_tui_pua_buffer(&mut buf, wm.config().glyphs);
    buf
}

fn fnv1a64(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x0000_0100_0000_01b3))
}

fn snapshot_text(buf: &Buffer) -> String {
    let mut bytes = Vec::new();
    for c in buf.content() {
        bytes.extend_from_slice(format!("{:?}|{:?}|{:?}|{:?};", c.symbol(), c.fg, c.bg, c.modifier).as_bytes());
    }
    format!("{}\nstyle-digest: {:016x}\n", buffer_to_snapshot_string(buf), fnv1a64(&bytes))
}

/// Asserts compose == direct render (symbols and styles), then pins the frame as a snapshot.
fn check(name: &str, wm: &WindowManager) {
    let want = direct(wm);
    let frame = wm.host_view().compose(COLS, ROWS);
    assert_eq!((frame.cols, frame.rows), (COLS, ROWS));
    assert_eq!(frame.cells.len(), usize::from(COLS) * usize::from(ROWS));
    let got = frame.to_buffer();
    assert_eq!(got.content(), want.content(), "{name}: compose diverged from the direct render");
    assert!(frame.title.ends_with("bilterm"), "title: {}", frame.title);
    let text = snapshot_text(&got);
    for needle in ["/home/", "/tmp/", "/Users/"] {
        assert!(!text.contains(needle), "host path {needle:?} leaked into {name}");
    }
    insta::assert_snapshot!(name, text);
}

#[test]
fn tiled() {
    with_temp_xdg(|| check("tiled", &fixture()));
}

#[test]
fn floating() {
    with_temp_xdg(|| {
        let mut wm = fixture();
        wm.set_layout_mode(WorkspaceLayoutMode::Stacked);
        wm.resize_all(Rect::new(0, 0, COLS, ROWS)).unwrap();
        check("floating", &wm);
    });
}

#[test]
fn modal() {
    with_temp_xdg(|| {
        let mut wm = fixture();
        wm.apply(Action::HelpToggle).unwrap();
        assert!(wm.is_help_visible());
        check("modal", &wm);
    });
}

#[test]
fn drawer() {
    with_temp_xdg(|| {
        let mut wm = fixture();
        wm.toggle_drawer();
        wm.drawer_mut().focused = true;
        check("drawer", &wm);
    });
}

#[test]
fn hud() {
    with_temp_xdg(|| {
        let mut wm = fixture();
        wm.apply(Action::AgentsHud(HudOp::Open)).unwrap();
        check("hud", &wm);
    });
}

#[test]
fn zoom() {
    with_temp_xdg(|| {
        let mut wm = fixture();
        wm.apply(Action::ZoomToggle).unwrap();
        assert!(wm.zoomed_pane().is_some());
        check("zoom", &wm);
    });
}

#[test]
fn compose_frame_resizes_and_clamps() {
    with_temp_xdg(|| {
        let mut wm = WindowManager::new_headless(24, 80);
        let f = wm.compose_frame(0, 9999).unwrap();
        assert_eq!((f.cols, f.rows), (1, 200));
        let f = wm.compose_frame(120, 40).unwrap();
        assert_eq!((f.cols, f.rows), (120, 40));
    });
}

/// 200x60 viewport, 8 panes. Measured ~ms-scale in release; the debug bound is deliberately
/// generous (one 60 Hz frame is 16.7 ms) so loaded CI hosts do not flake.
#[test]
fn compose_cost_budget_200x60_8_panes() {
    with_temp_xdg(|| {
        let (cols, rows) = (200u16, 60u16);
        let mut wm = WindowManager::new_headless(rows, cols);
        wm.set_tui_cell_grid_mode(true);
        for i in 0..7 {
            let id = wm.split_focused(if i % 2 == 0 { SplitDirection::Vertical } else { SplitDirection::Horizontal }).unwrap();
            wm.pane_mut(id).unwrap().process_pty_output(format!("pane {id}\r\n").repeat(40).as_bytes());
        }
        wm.resize_all(Rect::new(0, 0, cols, rows)).unwrap();
        assert_eq!(wm.pane_count(), 8);
        let _ = wm.host_view().compose(cols, rows); // warm-up
        let n = 30u32;
        let t = Instant::now();
        for _ in 0..n {
            std::hint::black_box(wm.host_view().compose(cols, rows));
        }
        let per = t.elapsed() / n;
        eprintln!("compose 200x60 x 8 panes: {per:?} per frame");
        assert!(per.as_millis() < 250, "compose too slow: {per:?}");
    });
}
