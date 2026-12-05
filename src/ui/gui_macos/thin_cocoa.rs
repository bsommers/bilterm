//! macOS window of the GUI thin client (`bilterm --thin-gui`, plan step 11f): an AppKit
//! `NSWindow` and the in-process GUI's CoreText canvas ([`MacosGuiCanvas`]), fed by the session
//! over channels ([`crate::thin::gui`]) instead of a local `WindowManager`. Decisions that need
//! no AppKit live in [`crate::thin::gui::mac_core`] (tested on every OS).
//!
//! - Event-driven: the loop blocks in `nextEventMatchingMask:untilDate:distantFuture`. A helper
//!   thread waits on the session's wake pipe and posts an application-defined `NSEvent`, so a
//!   new frame wakes the loop the same way a key does; nothing runs while nothing happens.
//! - AppKit needs the main thread: [`crate::thin::gui::run`] keeps it for this window and runs
//!   the session on the tokio workers.
//! - Fonts come from the client's own config and the zoom is client-local (`Cmd+=`/`Cmd+-`/
//!   `Cmd+0`, `Cmd`/`Ctrl`+wheel); the Retina backing scale is the DPI.

use std::ffi::c_int;

use super::*;
use crate::config::BiltermConfig;
use crate::input::keyenv::{HostOs, KeyEnv, Surface};
use crate::input::keyprofile::KeyProfile;
use crate::thin::gui::mac_core::{self, KeyRoute, MacGeometry, ViewChange};
use crate::thin::gui::window_core::{self, TextDump, ZoomStep};
use crate::thin::gui::{FromWindow, ToWindow, WindowEnds};
use crate::thin::gui_paint::{GuiDefaults, GuiSurfaces};
use crate::vt::snapshot::GridSnapshot;

type FromTx = tokio::sync::mpsc::UnboundedSender<FromWindow>;

const NS_EVENT_TYPE_APPLICATION_DEFINED: u64 = 15;
/// `subtype` of the wake event (any value; only this window posts application events).
const WAKE_SUBTYPE: i16 = 0x11F;

unsafe extern "C" {
    fn pthread_main_np() -> c_int;
}

#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {
    fn NSBeep();
}

#[allow(clippy::too_many_arguments)]
unsafe fn msg_send_other_event(
    cls: Id,
    s: Sel,
    ty: u64,
    loc: CGPoint,
    flags: u64,
    timestamp: f64,
    window_number: isize,
    context: Id,
    subtype: i16,
    data1: isize,
    data2: isize,
) -> Id {
    let f: unsafe extern "C" fn(Id, Sel, u64, CGPoint, u64, f64, isize, Id, i16, isize, isize) -> Id =
        unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { f(cls, s, ty, loc, flags, timestamp, window_number, context, subtype, data1, data2) }
}

unsafe fn msg_send_void_id_bool(obj: Id, s: Sel, a: Id, b: bool) {
    let f: unsafe extern "C" fn(Id, Sel, Id, bool) = unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { f(obj, s, a, b) }
}

/// A raw AppKit object handed to the wake thread (`NSApp` is a process-wide singleton and
/// `postEvent:atStart:` may be called from any thread).
struct SendId(Id);
// SAFETY: only used for `postEvent:atStart:` on the shared `NSApplication`.
unsafe impl Send for SendId {}

/// Posts one application-defined event so a blocked `nextEventMatchingMask:` returns.
fn post_wake(ns_app: Id) {
    unsafe {
        let pool = msg_send_id_0(msg_send_id_0(class(c"NSAutoreleasePool"), sel(c"alloc")), sel(c"init"));
        let ev = msg_send_other_event(
            class(c"NSEvent"),
            sel(c"otherEventWithType:location:modifierFlags:timestamp:windowNumber:context:subtype:data1:data2:"),
            NS_EVENT_TYPE_APPLICATION_DEFINED,
            CGPoint::default(),
            0,
            0.0,
            0,
            null_mut(),
            WAKE_SUBTYPE,
            0,
            0,
        );
        if !ev.is_null() {
            msg_send_void_id_bool(ns_app, sel(c"postEvent:atStart:"), ev, false);
        }
        msg_send_void_0(pool, sel(c"drain"));
    }
}

/// Turns wake-pipe bytes into posted events; ends (after a last wake) when the session is gone.
fn spawn_waker(wake: window_core::WakeRx, ns_app: Id) -> std::io::Result<()> {
    use std::os::fd::AsRawFd;
    let app = SendId(ns_app);
    std::thread::Builder::new().name("thin-gui-wake".into()).spawn(move || {
        let app = app;
        loop {
            let fd = wake.as_raw_fd();
            let ready = window_core::wait_readable(fd, fd, -1);
            if !(ready.display || ready.wake) {
                continue;
            }
            let gone = wake.drain();
            post_wake(app.0);
            if gone {
                break;
            }
        }
    })?;
    Ok(())
}

/// The window's AppKit objects and its CoreText canvas.
struct Win {
    ns_app: Id,
    window: Id,
    view: Id,
    canvas: MacosGuiCanvas,
}

impl Win {
    fn view_metrics(&self) -> (f64, f64, f64) {
        let b = unsafe { msg_send_rect_0(self.view, sel(c"bounds")) };
        let scale = unsafe { msg_send_f64_0(self.window, sel(c"backingScaleFactor")) };
        (b.size.width, b.size.height, scale)
    }

    fn is_open(&self) -> bool {
        unsafe { msg_send_bool_0(self.window, sel(c"isVisible")) & 1 != 0 || msg_send_bool_0(self.window, sel(c"isMiniaturized")) & 1 != 0 }
    }

    fn set_title(&self, title: &str) {
        let cf = create_cfstring(title);
        if !cf.is_null() {
            unsafe {
                msg_send_void_id(self.window, sel(c"setTitle:"), cf as Id);
                crate::ui::gui_font::macos_ct::CFRelease(cf);
            }
        }
    }

    /// Re-measures the font at the geometry's zoom and scale; returns the events to send.
    fn sync_font(&mut self, geo: &mut MacGeometry) -> Vec<FromWindow> {
        Self::sync_cell(&mut self.canvas, geo)
    }

    fn sync_cell(canvas: &mut MacosGuiCanvas, geo: &mut MacGeometry) -> Vec<FromWindow> {
        let (cw, ch, _) = canvas.sync_font(geo.font_prefs(), geo.scale);
        geo.set_cell(cw, ch)
    }

    fn present(&mut self, geo: &MacGeometry, surface: &GuiFrameSurface, bg: [u8; 4]) {
        let (w, h) = geo.win_px();
        let img = self.canvas.render_frame_cgimage(w, h, surface, bg);
        if img.is_null() {
            return;
        }
        unsafe {
            let layer = msg_send_id_0(self.view, sel(c"layer"));
            if !layer.is_null() {
                let tx = class(c"CATransaction");
                msg_send_void_0(tx, sel(c"begin"));
                msg_send_void_bool(tx, sel(c"setDisableActions:"), true);
                msg_send_void_f64(layer, sel(c"setContentsScale:"), geo.scale);
                msg_send_void_id(layer, sel(c"setContents:"), img.cast());
                msg_send_void_0(tx, sel(c"commit"));
            }
            CGImageRelease(img);
        }
    }
}

fn open_window(prefs: &crate::ui::gui_font::GuiFontPrefs) -> Result<Win> {
    let gui = |m: &str| crate::error::BiltermError::GuiUnavailable(m.into());
    if unsafe { pthread_main_np() } == 0 {
        return Err(gui("the macOS window must run on the main thread"));
    }
    let ns_app = unsafe { msg_send_id_0(class(c"NSApplication"), sel(c"sharedApplication")) };
    if ns_app.is_null() {
        return Err(gui("NSApplication is unavailable"));
    }
    unsafe {
        let _ = msg_send_bool_isize(ns_app, sel(c"setActivationPolicy:"), NS_APPLICATION_ACTIVATION_POLICY_REGULAR);
    }
    let (w, h) = crate::ui::gui_font::window_limits::DEFAULT_WINDOW_PX;
    let rect = CGRect { origin: CGPoint { x: 100.0, y: 100.0 }, size: CGSize { width: f64::from(w), height: f64::from(h) } };
    let style = NS_WINDOW_STYLE_MASK_TITLED | NS_WINDOW_STYLE_MASK_CLOSABLE | NS_WINDOW_STYLE_MASK_MINIATURIZABLE | NS_WINDOW_STYLE_MASK_RESIZABLE;
    let window = unsafe {
        let alloc = msg_send_id_0(class(c"NSWindow"), sel(c"alloc"));
        msg_send_init_window(alloc, sel(c"initWithContentRect:styleMask:backing:defer:"), rect, style, NS_BACKING_STORE_BUFFERED, false)
    };
    if window.is_null() {
        return Err(gui("NSWindow could not be created"));
    }
    let view = unsafe {
        msg_send_void_bool(window, sel(c"setReleasedWhenClosed:"), false);
        msg_send_void_0(window, sel(c"center"));
        let view = msg_send_id_0(window, sel(c"contentView"));
        msg_send_void_bool(view, sel(c"setWantsLayer:"), true);
        crate::ui::gui_font::apply_macos_dock_icon(ns_app);
        msg_send_void_0(ns_app, sel(c"finishLaunching"));
        msg_send_void_id(window, sel(c"makeKeyAndOrderFront:"), null_mut());
        msg_send_void_bool(ns_app, sel(c"activateIgnoringOtherApps:"), true);
        view
    };
    let scale = mac_core::clamp_scale(unsafe { msg_send_f64_0(window, sel(c"backingScaleFactor")) });
    let canvas = MacosGuiCanvas::new(prefs, scale);
    let win = Win { ns_app, window, view, canvas };
    win.set_title("bilterm");
    Ok(win)
}

/// The window's view of the session: what it last sent.
#[derive(Default)]
struct Painted {
    snap: Option<Box<GridSnapshot>>,
    notice: Option<String>,
    surfaces: GuiSurfaces,
    /// The latest host font notice (11d), applied by the run loop (it owns the geometry).
    font: Option<crate::attach::gui_layer::FontNotice>,
    dirty: bool,
}

impl Painted {
    /// Applies every queued session message; `true` when the session asked to quit or is gone.
    fn drain(&mut self, rx: &std::sync::mpsc::Receiver<ToWindow>, win: &Win) -> bool {
        use std::sync::mpsc::TryRecvError;
        loop {
            match rx.try_recv() {
                Ok(ToWindow::Frame(s)) => {
                    self.snap = Some(s);
                    self.dirty = true;
                }
                Ok(ToWindow::Surfaces { screen_cols, screen_rows, items }) => {
                    // Validated by the session; a decode failure here just keeps the cells.
                    let _ = self.surfaces.apply(screen_cols, screen_rows, &items);
                    self.dirty = true;
                }
                Ok(ToWindow::Layer(l)) => {
                    // Validated by the session; a mismatch here just keeps the previous layer.
                    let _ = self.surfaces.apply_layer(l.screen_cols, l.screen_rows, &l.overlays, &l.scroll);
                    self.dirty = true;
                }
                Ok(ToWindow::Font(f)) => self.font = Some(f),
                Ok(ToWindow::Notice(n)) => {
                    self.notice = n;
                    self.dirty = true;
                }
                Ok(ToWindow::Title(t)) => win.set_title(&t),
                Ok(ToWindow::Bell) => unsafe { NSBeep() },
                Ok(ToWindow::Quit) | Err(TryRecvError::Disconnected) => return true,
                Err(TryRecvError::Empty) => return false,
            }
        }
    }
}

/// Per-event input state: the drag cell (cell-granular on the wire) and a pending zoom.
#[derive(Default)]
struct InputState {
    last_drag: Option<(u16, u16)>,
    zoom: Option<ZoomStep>,
    close: bool,
}

fn send_all(tx: &FromTx, events: Vec<FromWindow>) {
    for e in events {
        let _ = tx.send(e);
    }
}

/// Translates one NSEvent; forwards everything except keys to AppKit (window chrome, resize).
fn handle_event(ev: Id, win: &Win, geo: &MacGeometry, keymap: &crate::input::keyprofile::EffectiveKeymap, compose: bool, tx: &FromTx, st: &mut InputState) {
    let ty = unsafe { msg_send_u64_0(ev, sel(c"type")) };
    let flags = unsafe { msg_send_u64_0(ev, sel(c"modifierFlags")) };
    let send = |e: Event| {
        let _ = tx.send(FromWindow::Input(e));
    };
    match ty {
        NS_EVENT_TYPE_KEY_DOWN => {
            let code = unsafe { msg_send_u16_0(ev, sel(c"keyCode")) };
            let chars = cfstring_to_string(unsafe { msg_send_id_0(ev, sel(c"characters")) }.cast());
            let ign = cfstring_to_string(unsafe { msg_send_id_0(ev, sel(c"charactersIgnoringModifiers")) }.cast());
            let is_bound = |k: KeyEvent| keymap.option_chord_wanted(k);
            let policy = OptionPolicy { compose_unbound: compose, is_bound: &is_bound };
            match translate_macos_key_event(code, flags, &chars, &ign, &policy).map(mac_core::route_key) {
                Some(KeyRoute::Send(e)) => send(e),
                Some(KeyRoute::Zoom(step)) => st.zoom = Some(step),
                Some(KeyRoute::Paste) => send(mac_core::paste_event(read_macos_pasteboard())),
                Some(KeyRoute::Close) => st.close = true,
                None => {}
            }
        }
        NS_EVENT_TYPE_KEY_UP | NS_EVENT_TYPE_APPLICATION_DEFINED => {}
        NS_EVENT_TYPE_SCROLL_WHEEL => {
            unsafe { msg_send_void_id(win.ns_app, sel(c"sendEvent:"), ev) };
            let dy = unsafe { msg_send_f64_0(ev, sel(c"scrollingDeltaY")) };
            if let Some(step) = mac_core::wheel_zoom(flags, dy) {
                st.zoom = Some(step);
            } else if let Some(kind) = mac_core::wheel_kind(dy) {
                let loc = unsafe { msg_send_point_0(ev, sel(c"locationInWindow")) };
                if let Some((column, row)) = geo.point_to_cell(loc.x, loc.y) {
                    send(Event::Mouse(MouseEvent { kind, column, row, modifiers: KeyModifiers::empty() }));
                }
            }
        }
        _ => {
            unsafe { msg_send_void_id(win.ns_app, sel(c"sendEvent:"), ev) };
            let Some(kind) = mac_core::mouse_kind(ty) else { return };
            let loc = unsafe { msg_send_point_0(ev, sel(c"locationInWindow")) };
            let Some((column, row)) = geo.point_to_cell(loc.x, loc.y) else { return };
            if kind == MouseEventKind::Drag(MouseButton::Left) {
                if st.last_drag == Some((column, row)) {
                    return;
                }
                st.last_drag = Some((column, row));
            } else {
                st.last_drag = None;
            }
            send(Event::Mouse(MouseEvent { kind, column, row, modifiers: mac_core::mouse_mods(flags) }));
        }
    }
}

/// Runs the thin client's macOS window until the user closes it or the session ends. Must be
/// called on the main thread.
pub fn run_thin_cocoa(ends: WindowEnds, cfg: BiltermConfig) -> Result<()> {
    let prefs = crate::ui::gui_font::GuiFontPrefs::from_config(&cfg);
    let mut win = open_window(&prefs)?;
    let (w_pt, h_pt, scale) = win.view_metrics();
    let mut geo = MacGeometry::new(prefs, cfg.font_scale_pct, scale, (w_pt, h_pt));
    let tx = ends.tx.clone();
    let (cw, ch, _) = win.canvas.sync_font(geo.font_prefs(), geo.scale);
    send_all(&tx, geo.start(cw, ch));
    spawn_waker(ends.wake, win.ns_app).map_err(|e| crate::error::BiltermError::GuiUnavailable(format!("wake thread: {e}")))?;

    let keymap = KeyProfile::resolve(&cfg.keys, &KeyEnv::new(HostOs::MacOs, Surface::Gui).with_kitty(true));
    let compose = keymap.profile() != crate::config::keys::KeyProfileName::Legacy;
    let defaults = GuiDefaults::from_config(&cfg);
    let mut painted = Painted { dirty: true, ..Painted::default() };
    let mut surface = GuiFrameSurface::new(geo.cell.0, geo.cell.1);
    let mut dump = TextDump::from_env();
    let mut input = InputState::default();
    let cls_pool = class(c"NSAutoreleasePool");
    let cls_date = class(c"NSDate");
    let sel_next = sel(c"nextEventMatchingMask:untilDate:inMode:dequeue:");
    'run: loop {
        let pool = unsafe { msg_send_id_0(msg_send_id_0(cls_pool, sel(c"alloc")), sel(c"init")) };
        let quit = painted.drain(&ends.rx, &win);
        if input.close || !win.is_open() {
            let _ = tx.send(FromWindow::Closed);
            unsafe { msg_send_void_0(pool, sel(c"drain")) };
            break 'run;
        }
        let (w_pt, h_pt, scale) = win.view_metrics();
        match geo.set_view(w_pt, h_pt, scale) {
            ViewChange::None => {}
            ViewChange::Resized(ev) => {
                send_all(&tx, ev);
                painted.dirty = true;
            }
            ViewChange::Rescaled => {
                let ev = win.sync_font(&mut geo);
                send_all(&tx, ev);
                painted.dirty = true;
            }
        }
        if let Some(f) = painted.font.take()
            && geo.apply_font_notice(&f)
        {
            let ev = win.sync_font(&mut geo);
            send_all(&tx, ev);
            painted.dirty = true;
        }
        if let Some(step) = input.zoom.take()
            && geo.apply_zoom(step)
        {
            let ev = win.sync_font(&mut geo);
            send_all(&tx, ev);
            painted.dirty = true;
        }
        if painted.dirty
            && let Some(s) = painted.snap.as_deref()
        {
            mac_core::compose_frame(s, &geo, defaults, &painted.surfaces, painted.notice.as_deref(), &mut surface);
            win.present(&geo, &surface, defaults.bg);
            if dump.enabled() {
                dump.record(s, &format!("--\nzoom={} cell={}x{} dpi={}\n", geo.zoom.pct, geo.cell.0, geo.cell.1, geo.dpi()));
            }
            painted.dirty = false;
        }
        if quit {
            unsafe { msg_send_void_0(pool, sel(c"drain")) };
            break 'run;
        }
        // Block until AppKit or the session (through the wake thread) has something, then take
        // everything already queued.
        let mut until = unsafe { msg_send_id_0(cls_date, sel(c"distantFuture")) };
        loop {
            let ev = unsafe { msg_send_next_event(win.ns_app, sel_next, NS_EVENT_MASK_ANY, until, NSDefaultRunLoopMode, true) };
            if ev.is_null() {
                break;
            }
            handle_event(ev, &win, &geo, &keymap, compose, &tx, &mut input);
            until = unsafe { msg_send_id_0(cls_date, sel(c"distantPast")) };
        }
        unsafe { msg_send_void_0(pool, sel(c"drain")) };
    }
    unsafe { msg_send_void_0(win.window, sel(c"close")) };
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The thin window's paint path without a window: composed grid -> CoreText canvas pixels,
    /// at 1x and Retina 2x, and a zoom step grows the cell.
    #[test]
    fn composed_grid_paints_glyph_pixels_through_the_coretext_canvas() {
        let cfg = BiltermConfig::default();
        let defaults = GuiDefaults { fg: [255, 255, 255, 255], bg: [0, 0, 0, 255] };
        let mut snap = GridSnapshot::empty(2, 10);
        snap.grid_rows[0].cells[0].grapheme = "M".into();
        for scale in [1.0, 2.0] {
            let prefs = crate::ui::gui_font::GuiFontPrefs::from_config(&cfg);
            let mut geo = MacGeometry::new(prefs, 100, scale, (400.0, 200.0));
            let mut canvas = MacosGuiCanvas::new(geo.font_prefs(), geo.scale);
            let (cw, ch, _) = canvas.sync_font(geo.font_prefs(), geo.scale);
            geo.start(cw, ch);
            let mut surface = GuiFrameSurface::new(cw, ch);
            mac_core::compose_frame(&snap, &geo, defaults, &GuiSurfaces::default(), None, &mut surface);
            let (w, h) = geo.win_px();
            let img = canvas.render_frame_cgimage(w, h, &surface, defaults.bg);
            assert!(!img.is_null());
            unsafe { CGImageRelease(img) };
            let lit = |x0: u32, x1: u32, y0: u32, y1: u32| (y0..y1).any(|y| (x0..x1).any(|x| canvas.pixels[(y * w + x) as usize] & 0x00FF_FFFF > 0x0040_4040));
            let (cw, ch) = (u32::from(cw), u32::from(ch));
            assert!(lit(0, cw, 0, ch), "glyph pixels in cell 0,0 at {scale}x");
            assert!(!lit(cw * 3, cw * 9, ch, ch * 2), "blank cells stay background at {scale}x");
            let before = geo.cell;
            assert!(geo.apply_zoom(ZoomStep::In) && geo.apply_zoom(ZoomStep::In));
            let ev = Win::sync_cell(&mut canvas, &mut geo);
            assert!(geo.cell.1 > before.1, "zoom grows the cell at {scale}x");
            assert!(matches!(ev.first(), Some(FromWindow::CellPx(..))));
        }
    }
}
