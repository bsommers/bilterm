//! X11 window of the GUI thin client (`bilterm --thin-gui`, plan PR 11): the in-process GUI's
//! window and Xft canvas, fed by the session over channels ([`crate::thin::gui`]) instead of a
//! local `WindowManager`. It sends input as crossterm events (cell-granular) and its geometry,
//! and paints whatever composed grid, surfaces and notice the session last sent. Fonts come from
//! the client's own config ([`GuiFontPrefs::from_config`]; client-owned in thin mode).

use std::ffi::CString;
use std::time::{Duration, Instant};

use super::*;
use crate::thin::gui::{FromWindow, ToWindow, WindowEnds};
use crate::thin::gui_paint::{grid_to_surface, overlay_notice, GuiDefaults, GuiSurfaces};
use crate::vt::snapshot::GridSnapshot;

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
            "gui-thin: frames={} paint(prep+present) p50={p50:.2?} p95={p95:.2?} key->painted n={} p50={i50:.2?} p95={i95:.2?}",
            self.frames,
            self.input_to_paint.len()
        );
    }
}

fn grid_for(win_w: u32, win_h: u32, cw: u16, ch: u16) -> (u16, u16) {
    let c = (win_w / u32::from(cw.max(1))).clamp(20, 500) as u16;
    let r = (win_h / u32::from(ch.max(1))).clamp(6, 200) as u16;
    (c, r)
}

pub fn run_thin_x11(ends: WindowEnds, cfg: crate::config::BiltermConfig) -> Result<()> {
    let gui = |m: &str| crate::error::BiltermError::GuiUnavailable(m.into());
    let api = X11Api::load().ok_or_else(|| gui("libX11 could not be loaded"))?;
    let dpy = unsafe { (api.x_open_display)(null()) };
    if dpy.is_null() {
        return Err(gui("cannot open the X display (DISPLAY unset or unreachable)"));
    }
    let font_prefs = GuiFontPrefs::from_config(&cfg);
    let defaults = GuiDefaults::from_config(&cfg);
    let root = unsafe { (api.x_default_root_window)(dpy) };
    let (mut win_w, mut win_h) = DEFAULT_WINDOW_PX;
    let win = unsafe { (api.x_create_simple_window)(dpy, root, 80, 60, win_w, win_h, 0, 0, 0) };
    let mut wm_delete = unsafe { (api.x_intern_atom)(dpy, c"WM_DELETE_WINDOW".as_ptr(), 0) };
    let title = CString::new("bilterm").unwrap_or_default();
    unsafe {
        (api.x_store_name)(dpy, win, title.as_ptr());
        (api.x_set_wm_protocols)(dpy, win, &mut wm_delete, 1);
        (api.x_select_input)(dpy, win, KEY_PRESS_MASK | BUTTON_PRESS_MASK | BUTTON_RELEASE_MASK | POINTER_MOTION_MASK | EXPOSURE_MASK | STRUCTURE_NOTIFY_MASK);
        (api.x_map_window)(dpy, win);
    }
    let mut canvas = X11GuiCanvas::new(&api, dpy, win, &font_prefs);
    let (mut cw, mut ch) = (canvas.cell_width_px, canvas.cell_height_px);
    publish_size_hints(&api, dpy, win, cw, ch, win_w, win_h);
    let mut grid = grid_for(win_w, win_h, cw, ch);
    let tx = ends.tx.clone();
    let _ = tx.send(FromWindow::CellPx(cw, ch));
    let _ = tx.send(FromWindow::Resize { cols: grid.0, rows: grid.1, px_w: win_w, px_h: win_h });
    let send_input = |ev: Event| {
        let _ = tx.send(FromWindow::Input(ev));
    };

    let mut snap: Option<Box<GridSnapshot>> = None;
    let mut notice: Option<String> = None;
    let mut surfaces = GuiSurfaces::default();
    let mut surface = GuiFrameSurface::new(cw, ch);
    let mut stats = Stats::default();
    let mut pending_input: Option<Instant> = None;
    let (mut dirty, mut left_down, mut last_motion) = (true, false, None::<(u16, u16)>);
    'run: loop {
        while unsafe { (api.x_pending)(dpy) } > 0 {
            let mut xev = XEvent { pad: [0; 24] };
            unsafe { (api.x_next_event)(dpy, &mut xev) };
            let vp = Rect::new(0, 0, grid.0, grid.1);
            match unsafe { xev.type_ } {
                KEY_PRESS => {
                    let mut kev = unsafe { xev.key };
                    if let Some(k) = translate_x11_key_event(&api, &mut kev) {
                        pending_input.get_or_insert_with(Instant::now);
                        send_input(Event::Key(k));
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
                    send_input(Event::Mouse(MouseEvent { kind, column, row, modifiers }));
                }
                MOTION_NOTIFY => {
                    let mev = unsafe { xev.motion };
                    let (column, row) = pixel_to_cell_coords(mev.x, mev.y, cw, ch, vp);
                    // Cell-granular on the wire: sub-cell motion is never sent.
                    if left_down || last_motion != Some((column, row)) {
                        last_motion = Some((column, row));
                        let kind = if left_down { MouseEventKind::Drag(MouseButton::Left) } else { MouseEventKind::Moved };
                        send_input(Event::Mouse(MouseEvent { kind, column, row, modifiers: modifiers_from_x11_state(mev.state) }));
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
                            let _ = tx.send(FromWindow::Resize { cols: grid.0, rows: grid.1, px_w: win_w, px_h: win_h });
                        }
                        dirty = true;
                    }
                }
                EXPOSE => dirty = true,
                CLIENT_MESSAGE => {
                    let cme = unsafe { xev.client_message };
                    if cme.data_l[0] as c_ulong == wm_delete {
                        let _ = tx.send(FromWindow::Closed);
                        break 'run;
                    }
                }
                _ => {}
            }
        }
        loop {
            match ends.rx.try_recv() {
                Ok(ToWindow::Frame(s)) => {
                    snap = Some(s);
                    dirty = true;
                }
                Ok(ToWindow::Surfaces { screen_cols, screen_rows, items }) => {
                    // Validated by the session; a decode failure here just keeps the cells.
                    let _ = surfaces.apply(screen_cols, screen_rows, &items);
                    dirty = true;
                }
                Ok(ToWindow::Notice(n)) => {
                    notice = n;
                    dirty = true;
                }
                Ok(ToWindow::Title(t)) => {
                    if let Ok(t) = CString::new(t) {
                        unsafe { (api.x_store_name)(dpy, win, t.as_ptr()) };
                    }
                }
                Ok(ToWindow::Bell) => {
                    if let Some(bell) = api.x_bell {
                        unsafe { bell(dpy, 0) };
                    }
                }
                Ok(ToWindow::Quit) | Err(std::sync::mpsc::TryRecvError::Disconnected) => break 'run,
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
            }
        }
        if dirty && let Some(s) = snap.as_deref() {
            let t = Instant::now();
            let (ncw, nch, _) = canvas.sync_font(&font_prefs);
            if (ncw, nch) != (cw, ch) {
                (cw, ch) = (ncw, nch);
                publish_size_hints(&api, dpy, win, cw, ch, win_w, win_h);
                let _ = tx.send(FromWindow::CellPx(cw, ch));
                grid = grid_for(win_w, win_h, cw, ch);
                let _ = tx.send(FromWindow::Resize { cols: grid.0, rows: grid.1, px_w: win_w, px_h: win_h });
            }
            grid_to_surface(s, cw, ch, cfg.font_size_pt, defaults, &mut surface);
            surfaces.push_textures(cw, ch, &mut surface.images);
            if let Some(n) = notice.as_deref() {
                overlay_notice(&mut surface, n, defaults);
            }
            canvas.present_frame(&surface, defaults.bg, win_w, win_h);
            stats.frames += 1;
            stats.paint.push(t.elapsed());
            if let Some(at) = pending_input.take() {
                stats.input_to_paint.push(at.elapsed());
            }
            dirty = false;
        }
        std::thread::sleep(Duration::from_millis(4));
    }
    drop(canvas);
    unsafe {
        (api.x_destroy_window)(dpy, win);
        (api.x_close_display)(dpy);
    }
    if std::env::var_os("BILTERM_GUI_SPIKE_STATS").is_some() {
        stats.print();
    }
    Ok(())
}
