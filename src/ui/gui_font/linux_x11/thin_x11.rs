//! X11 window for the GUI thin-client spike (`bilterm --thin-gui`, PR 11): the in-process GUI's
//! window and Xft canvas, fed by the host's composed cell stream instead of a local
//! `WindowManager`. Input becomes wire `Event`s (cell-granular, like the TUI thin client). A
//! private headless `WindowManager` exists only because [`X11GuiCanvas`] reads its font settings
//! from one; the port replaces that with a client-side font config.

use std::ffi::CString;
use std::time::{Duration, Instant};

use super::*;
use crate::attach::compose::SCREEN_PANE;
use crate::attach::msg::{ByeReason, ClientMsg};
use crate::thin::gui::{gui_client_info, Bridge};
use crate::thin::gui_paint::{prepare_frame, GuiDefaults, GuiSurfaces};
use crate::thin::screen::{Applied, Screen};
use crate::thin::translate::translate;

/// Input-to-paint samples and per-frame paint cost, printed on exit with `BILTERM_GUI_SPIKE_STATS=1`.
#[derive(Default)]
struct Stats {
    frames: usize,
    paint: Vec<Duration>,
    input_to_paint: Vec<Duration>,
}

fn pct(v: &mut [Duration], p: usize) -> Duration {
    if v.is_empty() {
        return Duration::ZERO;
    }
    v.sort();
    v[(v.len() * p / 100).min(v.len() - 1)]
}

impl Stats {
    fn print(&mut self) {
        let (p50, p95) = (pct(&mut self.paint, 50), pct(&mut self.paint, 95));
        let (i50, i95) = (pct(&mut self.input_to_paint, 50), pct(&mut self.input_to_paint, 95));
        eprintln!(
            "gui-spike: frames={} paint(prep+present) p50={p50:.2?} p95={p95:.2?} key->painted n={} p50={i50:.2?} p95={i95:.2?}",
            self.frames,
            self.input_to_paint.len()
        );
    }
}

fn send_events(tx: &tokio::sync::mpsc::UnboundedSender<ClientMsg>, ev: &Event, px: (u32, u32)) {
    if let Ok(list) = translate(ev, (Some(px.0), Some(px.1))) {
        for ev in list {
            let _ = tx.send(ClientMsg::Event { ev });
        }
    }
}

fn grid_for(win_w: u32, win_h: u32, cw: u16, ch: u16) -> (u16, u16) {
    let c = (win_w / u32::from(cw.max(1))).clamp(20, 500) as u16;
    let r = (win_h / u32::from(ch.max(1))).clamp(6, 200) as u16;
    (c, r)
}

pub fn run_thin_x11(bridge: Bridge, cfg: crate::config::BiltermConfig) -> Result<()> {
    let gui = |m: &str| crate::error::BiltermError::GuiUnavailable(m.into());
    let api = X11Api::load().ok_or_else(|| gui("libX11 could not be loaded"))?;
    let dpy = unsafe { (api.x_open_display)(null()) };
    if dpy.is_null() {
        return Err(gui("cannot open the X display (DISPLAY unset or unreachable)"));
    }
    let mut font_wm = WindowManager::new_headless(24, 80);
    font_wm.apply_config(cfg.clone());
    let defaults = GuiDefaults::from_config(&cfg);
    let root = unsafe { (api.x_default_root_window)(dpy) };
    let (mut win_w, mut win_h) = DEFAULT_WINDOW_PX;
    let win = unsafe { (api.x_create_simple_window)(dpy, root, 80, 60, win_w, win_h, 0, 0, 0) };
    let mut wm_delete = unsafe { (api.x_intern_atom)(dpy, c"WM_DELETE_WINDOW".as_ptr(), 0) };
    let title = CString::new("Bilterm (thin GUI spike)").unwrap_or_default();
    unsafe {
        (api.x_store_name)(dpy, win, title.as_ptr());
        (api.x_set_wm_protocols)(dpy, win, &mut wm_delete, 1);
        (api.x_select_input)(dpy, win, KEY_PRESS_MASK | BUTTON_PRESS_MASK | BUTTON_RELEASE_MASK | POINTER_MOTION_MASK | EXPOSURE_MASK | STRUCTURE_NOTIFY_MASK);
        (api.x_map_window)(dpy, win);
    }
    let mut canvas = X11GuiCanvas::new(&api, dpy, win, &font_wm);
    let (mut cw, mut ch) = (canvas.cell_width_px, canvas.cell_height_px);
    publish_size_hints(&api, dpy, win, cw, ch, win_w, win_h);
    let mut grid = grid_for(win_w, win_h, cw, ch);
    let tx = bridge.tx.clone();
    let _ = tx.send(ClientMsg::ClientInfo { info: gui_client_info((cw, ch)) });
    let resize = |grid: (u16, u16), w: u32, h: u32| ClientMsg::Event { ev: crate::attach::compose::ClientEvent::Resize { cols: grid.0, rows: grid.1, px_w: Some(w), px_h: Some(h) } };
    let _ = tx.send(resize(grid, win_w, win_h));

    let mut screen = Screen::default();
    let mut surfaces = GuiSurfaces::default();
    let mut surface = GuiFrameSurface::new(cw, ch);
    let mut stats = Stats::default();
    let mut pending_input: Option<Instant> = None;
    let (mut dirty, mut left_down, mut last_motion) = (true, false, None::<(u16, u16)>);
    let result = 'run: loop {
        while unsafe { (api.x_pending)(dpy) } > 0 {
            let mut xev = XEvent { pad: [0; 24] };
            unsafe { (api.x_next_event)(dpy, &mut xev) };
            let vp = Rect::new(0, 0, grid.0, grid.1);
            match unsafe { xev.type_ } {
                KEY_PRESS => {
                    let mut kev = unsafe { xev.key };
                    if let Some(k) = translate_x11_key_event(&api, &mut kev) {
                        pending_input.get_or_insert_with(Instant::now);
                        send_events(&tx, &Event::Key(k), (win_w, win_h));
                    }
                }
                BUTTON_PRESS | BUTTON_RELEASE => {
                    let bev = unsafe { xev.button };
                    let (column, row) = pixel_to_cell_coords(bev.x, bev.y, cw, ch, vp);
                    let modifiers = modifiers_from_x11_state(bev.state);
                    let down = unsafe { xev.type_ } == BUTTON_PRESS;
                    let kind = match (bev.button, down) {
                        (1, true) => { left_down = true; MouseEventKind::Down(MouseButton::Left) }
                        (1, false) => { left_down = false; MouseEventKind::Up(MouseButton::Left) }
                        (2, true) => MouseEventKind::Down(MouseButton::Middle),
                        (3, true) => MouseEventKind::Down(MouseButton::Right),
                        (4, true) => MouseEventKind::ScrollUp,
                        (5, true) => MouseEventKind::ScrollDown,
                        _ => continue,
                    };
                    send_events(&tx, &Event::Mouse(MouseEvent { kind, column, row, modifiers }), (win_w, win_h));
                }
                MOTION_NOTIFY => {
                    let mev = unsafe { xev.motion };
                    let (column, row) = pixel_to_cell_coords(mev.x, mev.y, cw, ch, vp);
                    // Cell-granular on the wire: sub-cell motion is never sent.
                    if left_down || last_motion != Some((column, row)) {
                        last_motion = Some((column, row));
                        let kind = if left_down { MouseEventKind::Drag(MouseButton::Left) } else { MouseEventKind::Moved };
                        send_events(&tx, &Event::Mouse(MouseEvent { kind, column, row, modifiers: modifiers_from_x11_state(mev.state) }), (win_w, win_h));
                    }
                }
                CONFIGURE_NOTIFY => {
                    let cev = unsafe { xev.configure };
                    let (nw, nh) = (cev.width.max(0) as u32, cev.height.max(0) as u32);
                    if (nw, nh) != (win_w, win_h) && !is_below_min(nw, nh, cw, ch) {
                        (win_w, win_h) = (nw, nh);
                        let g = grid_for(win_w, win_h, cw, ch);
                        if g != grid {
                            grid = g;
                            let _ = tx.send(resize(grid, win_w, win_h));
                        }
                        dirty = true;
                    }
                }
                EXPOSE => dirty = true,
                CLIENT_MESSAGE => {
                    let cme = unsafe { xev.client_message };
                    if cme.data_l[0] as c_ulong == wm_delete {
                        break 'run Ok(());
                    }
                }
                _ => {}
            }
        }
        loop {
            let msg = match bridge.rx.try_recv() {
                Ok(Some(m)) => m,
                Ok(None) | Err(std::sync::mpsc::TryRecvError::Disconnected) => break 'run Err(gui("host connection lost (the spike does not reconnect)")),
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
            };
            match screen.apply(msg) {
                Ok(Applied::Frame { seq }) => {
                    dirty = true;
                    let _ = tx.send(ClientMsg::Ack { pane: SCREEN_PANE, seq });
                    if let Some(t) = screen.take_title().and_then(|t| CString::new(t).ok()) {
                        unsafe { (api.x_store_name)(dpy, win, t.as_ptr()) };
                    }
                }
                Ok(Applied::Surfaces { screen_cols, screen_rows, items }) => {
                    if surfaces.apply(screen_cols, screen_rows, &items).is_ok() {
                        dirty = true;
                    }
                }
                Ok(Applied::Bye(ByeReason::ClientQuit | ByeReason::HostShutdown)) => break 'run Ok(()),
                Ok(Applied::Bye(r)) => break 'run Err(gui(&format!("host said bye: {r:?}"))),
                // Spike: clipboard, bell, URL opening and host errors are not wired.
                Ok(_) => {}
                Err(e) => break 'run Err(gui(&format!("protocol error: {e}"))),
            }
        }
        if dirty && screen.has_frame() {
            let t = Instant::now();
            // The font follows the client's own config (a host-side `:font` change is not seen).
            let (ncw, nch, _) = canvas.sync_font(&font_wm);
            if (ncw, nch) != (cw, ch) {
                (cw, ch) = (ncw, nch);
                publish_size_hints(&api, dpy, win, cw, ch, win_w, win_h);
            }
            prepare_frame(&mut screen, &surfaces, cw, ch, cfg.font_size_pt, defaults, &mut surface);
            canvas.present_frame(&surface, defaults.bg, win_w, win_h);
            stats.frames += 1;
            stats.paint.push(t.elapsed());
            if let Some(at) = pending_input.take() {
                stats.input_to_paint.push(at.elapsed());
            }
            dirty = false;
        }
        std::thread::sleep(Duration::from_millis(4));
    };
    drop(tx);
    drop(canvas);
    unsafe {
        (api.x_destroy_window)(dpy, win);
        (api.x_close_display)(dpy);
    }
    if std::env::var_os("BILTERM_GUI_SPIKE_STATS").is_some() {
        stats.print();
    }
    result
}
