//! Platform-neutral half of the GUI thin client's macOS window (plan step 11f): everything the
//! CoreText window decides that needs no AppKit, so it builds and is tested on Linux too.
//!
//! - Key routing: `Cmd+=`/`Cmd+-`/`Cmd+0` are the client-local zoom (the macOS spelling of the
//!   X11 window's `Ctrl` chords; plan decision 4, they never reach the host), `Cmd+Q` closes the
//!   window (detach), `Cmd+V` pastes the local pasteboard, and every other chord goes to the host
//!   as a key (`Cmd` as `SUPER`, which the host's GUI `KeyEnv` resolves as `Primary`).
//! - Geometry: AppKit sizes are points; the canvas paints backing pixels at the window's
//!   `backingScaleFactor` (the Retina scale is the macOS DPI: 72 x scale).
//! - Painting: [`compose_frame`] turns the session's grid, surfaces and notice into the frame the
//!   CoreText canvas rasterizes.
//! - Live resize: while the user drags the window edge the window repaints at every new size,
//!   but [`ResizeGate`] sends the new grid to the host at most every [`LIVE_RESIZE_GAP`], and the
//!   last one when the drag ends ([`gate_resize`]).

use std::time::{Duration, Instant};

use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEventKind};
use ratatui::layout::Rect;

use super::window_core::{self, ClientZoom, ZoomStep};
use super::FromWindow;
use crate::thin::gui_paint::{grid_to_surface, overlay_notice, GuiDefaults, GuiSurfaces};
use crate::ui::gui_font::GuiFontPrefs;
use crate::ui::gui_macos_keys::{MacGuiKeyAction, NS_EVENT_MODIFIER_COMMAND, NS_EVENT_MODIFIER_CONTROL, NS_EVENT_MODIFIER_OPTION, NS_EVENT_MODIFIER_SHIFT};
use crate::ui::renderer::GuiFrameSurface;
use crate::vt::snapshot::GridSnapshot;

/// macOS points per inch: a 1x backing scale is 72 DPI, Retina 2x is 144.
pub const POINTS_PER_INCH: f64 = 72.0;

/// What a translated key does in the thin window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeyRoute {
    /// Send to the host.
    Send(Event),
    /// Client-local font zoom.
    Zoom(ZoomStep),
    /// Read the local pasteboard, then send it ([`paste_event`]).
    Paste,
    /// Close the window (the session detaches).
    Close,
}

fn cmd(c: char) -> Event {
    Event::Key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::SUPER))
}

/// Routes a translated key. Copy, cut and select-all are the host's (its selection, its
/// clipboard, which comes back over `OSC 52`), so they go as their `Cmd` chords.
pub fn route_key(action: MacGuiKeyAction) -> KeyRoute {
    match action {
        MacGuiKeyAction::CrosstermKey(k) => KeyRoute::Send(Event::Key(k)),
        MacGuiKeyAction::FontZoomIn => KeyRoute::Zoom(ZoomStep::In),
        MacGuiKeyAction::FontZoomOut => KeyRoute::Zoom(ZoomStep::Out),
        MacGuiKeyAction::FontZoomReset => KeyRoute::Zoom(ZoomStep::Reset),
        MacGuiKeyAction::CopySelection => KeyRoute::Send(cmd('c')),
        MacGuiKeyAction::CutSelection => KeyRoute::Send(cmd('x')),
        MacGuiKeyAction::SelectAll => KeyRoute::Send(cmd('a')),
        MacGuiKeyAction::PasteClipboard => KeyRoute::Paste,
        MacGuiKeyAction::Quit => KeyRoute::Close,
    }
}

/// `Cmd+V`: the pasteboard's text as a paste (the client owns its clipboard, like the terminal
/// emulator under `bilterm --thin`); with no text the chord itself goes to the host.
pub fn paste_event(text: Option<String>) -> Event {
    match text {
        Some(t) if !t.is_empty() => Event::Paste(t),
        _ => cmd('v'),
    }
}

/// Mouse modifiers from `NSEventModifierFlags` (Shift, Control, Option as Alt).
pub fn mouse_mods(flags: u64) -> KeyModifiers {
    let mut m = KeyModifiers::empty();
    for (bit, k) in [(NS_EVENT_MODIFIER_SHIFT, KeyModifiers::SHIFT), (NS_EVENT_MODIFIER_CONTROL, KeyModifiers::CONTROL), (NS_EVENT_MODIFIER_OPTION, KeyModifiers::ALT)] {
        if flags & bit != 0 {
            m |= k;
        }
    }
    m
}

/// `Cmd+wheel` or `Ctrl+wheel` zooms the font (like the in-process macOS GUI); `None` for a
/// plain scroll or a zero delta.
pub fn wheel_zoom(flags: u64, dy: f64) -> Option<ZoomStep> {
    (dy.abs() > 0.01 && flags & (NS_EVENT_MODIFIER_CONTROL | NS_EVENT_MODIFIER_COMMAND) != 0).then_some(if dy > 0.0 { ZoomStep::In } else { ZoomStep::Out })
}

/// A plain scroll's mouse kind; `None` for a zero delta.
pub fn wheel_kind(dy: f64) -> Option<MouseEventKind> {
    (dy.abs() > 0.01).then_some(if dy > 0.0 { MouseEventKind::ScrollUp } else { MouseEventKind::ScrollDown })
}

/// NSEvent mouse button types (`NSEventType`).
pub mod ns_mouse {
    pub const LEFT_DOWN: u64 = 1;
    pub const LEFT_UP: u64 = 2;
    pub const RIGHT_DOWN: u64 = 3;
    pub const RIGHT_UP: u64 = 4;
    pub const LEFT_DRAGGED: u64 = 6;
    pub const OTHER_DOWN: u64 = 25;
    pub const OTHER_UP: u64 = 26;
}

/// The crossterm kind of an NSEvent mouse button type.
pub fn mouse_kind(ns_type: u64) -> Option<MouseEventKind> {
    Some(match ns_type {
        ns_mouse::LEFT_DOWN => MouseEventKind::Down(MouseButton::Left),
        ns_mouse::LEFT_UP => MouseEventKind::Up(MouseButton::Left),
        ns_mouse::LEFT_DRAGGED => MouseEventKind::Drag(MouseButton::Left),
        ns_mouse::RIGHT_DOWN => MouseEventKind::Down(MouseButton::Right),
        ns_mouse::RIGHT_UP => MouseEventKind::Up(MouseButton::Right),
        ns_mouse::OTHER_DOWN => MouseEventKind::Down(MouseButton::Middle),
        ns_mouse::OTHER_UP => MouseEventKind::Up(MouseButton::Middle),
        _ => return None,
    })
}

/// A sane backing scale (1x..=4x; garbage is 1x).
pub fn clamp_scale(scale: f64) -> f64 {
    if scale.is_finite() { scale.clamp(1.0, 4.0) } else { 1.0 }
}

/// The DPI a backing scale stands for (72 x scale, clamped like X11's `Xft.dpi`).
pub fn scale_dpi(scale: f64) -> u32 {
    window_core::clamp_dpi((POINTS_PER_INCH * clamp_scale(scale)).round() as u32)
}

/// Backing pixels for a view of `w_pt` x `h_pt` points (at least 160 x 100 points).
pub fn backing_px(w_pt: f64, h_pt: f64, scale: f64) -> (u32, u32) {
    let s = clamp_scale(scale);
    let px = |v: f64, min: f64| (if v.is_finite() { v.max(min) } else { min } * s).round() as u32;
    (px(w_pt, 160.0), px(h_pt, 100.0))
}

/// What changed when the view was re-measured.
#[derive(Debug)]
pub enum ViewChange {
    None,
    /// New size at the same scale; the events to send (empty when the grid stayed).
    Resized(Vec<FromWindow>),
    /// The backing scale changed (moved to another display): re-measure the font, then call
    /// [`MacGeometry::set_cell`].
    Rescaled,
}

/// The window's font and geometry state: zoom, Retina scale, view size, cell size and grid.
#[derive(Debug)]
pub struct MacGeometry {
    prefs: GuiFontPrefs,
    base_pt: u16,
    pub zoom: ClientZoom,
    pub scale: f64,
    pub view_pt: (f64, f64),
    pub cell: (u16, u16),
    pub grid: (u16, u16),
}

impl MacGeometry {
    /// Starts at the configured font scale (`font_scale_pct`); the cell is measured later.
    pub fn new(prefs: GuiFontPrefs, scale_pct: u16, scale: f64, view_pt: (f64, f64)) -> Self {
        let mut g = Self { base_pt: prefs.size_pt, prefs, zoom: ClientZoom::from_pct(scale_pct), scale: clamp_scale(scale), view_pt, cell: (0, 0), grid: (0, 0) };
        g.prefs.pane_size_pt = g.zoom.size_pt(g.base_pt);
        g
    }

    /// The prefs to rasterize with (`pane_size_pt` is the zoomed size the CoreText canvas uses).
    pub fn font_prefs(&self) -> &GuiFontPrefs {
        &self.prefs
    }

    /// The zoomed point size.
    pub fn font_pt(&self) -> u16 {
        self.prefs.pane_size_pt
    }

    pub fn win_px(&self) -> (u32, u32) {
        backing_px(self.view_pt.0, self.view_pt.1, self.scale)
    }

    pub fn dpi(&self) -> u32 {
        scale_dpi(self.scale)
    }

    /// The current grid as a resize message.
    pub fn resize_event(&self) -> FromWindow {
        let (px_w, px_h) = self.win_px();
        FromWindow::Resize { cols: self.grid.0, rows: self.grid.1, px_w, px_h }
    }

    /// The events a fresh window sends: its cell size, then its grid (always both).
    pub fn start(&mut self, cw: u16, ch: u16) -> Vec<FromWindow> {
        self.cell = (cw, ch);
        let (w, h) = self.win_px();
        self.grid = window_core::grid_for(w, h, cw, ch);
        vec![FromWindow::CellPx(cw, ch), self.resize_event()]
    }

    /// A measured cell size: on change, the new cell px then (when it moved) the new grid.
    pub fn set_cell(&mut self, cw: u16, ch: u16) -> Vec<FromWindow> {
        if (cw, ch) == self.cell {
            return Vec::new();
        }
        self.cell = (cw, ch);
        let mut out = vec![FromWindow::CellPx(cw, ch)];
        let (w, h) = self.win_px();
        let g = window_core::grid_for(w, h, cw, ch);
        if g != self.grid {
            self.grid = g;
            out.push(self.resize_event());
        }
        out
    }

    /// Re-measures the view (points) and backing scale.
    pub fn set_view(&mut self, w_pt: f64, h_pt: f64, scale: f64) -> ViewChange {
        let scale = clamp_scale(scale);
        let old_px = self.win_px();
        let rescaled = (scale - self.scale).abs() > 0.01;
        self.view_pt = (w_pt, h_pt);
        self.scale = scale;
        if rescaled {
            return ViewChange::Rescaled;
        }
        let (w, h) = self.win_px();
        if (w, h) == old_px {
            return ViewChange::None;
        }
        let g = window_core::grid_for(w, h, self.cell.0, self.cell.1);
        if g == self.grid {
            return ViewChange::Resized(Vec::new());
        }
        self.grid = g;
        ViewChange::Resized(vec![self.resize_event()])
    }

    /// Applies a zoom step to the font size; `true` if the size changed (re-measure, then
    /// [`MacGeometry::set_cell`]).
    pub fn apply_zoom(&mut self, step: ZoomStep) -> bool {
        if !self.zoom.apply(step) {
            return false;
        }
        let pt = self.zoom.size_pt(self.base_pt);
        std::mem::replace(&mut self.prefs.pane_size_pt, pt) != pt
    }

    /// Applies a host `:font` / `:fontsize` notice (11d) like the X11 window: family, base size
    /// and zoom. `true` if the rasterized font changed (re-measure, then [`MacGeometry::set_cell`]).
    pub fn apply_font_notice(&mut self, f: &crate::attach::gui_layer::FontNotice) -> bool {
        let (family, pt) = (self.prefs.family.clone(), self.prefs.pane_size_pt);
        if !window_core::apply_font_notice(&mut self.prefs, &mut self.base_pt, &mut self.zoom, f) {
            return false;
        }
        self.prefs.size_pt = self.base_pt;
        self.prefs.pane_size_pt = self.zoom.size_pt(self.base_pt);
        self.prefs.family != family || self.prefs.pane_size_pt != pt
    }

    /// The cell under a point in window coordinates (AppKit: origin bottom-left); `None`
    /// outside the view.
    pub fn point_to_cell(&self, x: f64, y: f64) -> Option<(u16, u16)> {
        let (w, h) = self.view_pt;
        if !(x >= 0.0 && x < w && y >= 0.0 && y < h) {
            return None;
        }
        let px = (x * self.scale) as i32;
        let py = ((h - y) * self.scale) as i32;
        Some(crate::ui::gui_window::pixel_to_cell_coords(px, py, self.cell.0, self.cell.1, Rect::new(0, 0, self.grid.0, self.grid.1)))
    }
}

/// The shortest gap between two grid changes sent to the host during a live-resize drag.
pub const LIVE_RESIZE_GAP: Duration = Duration::from_millis(50);

/// Rate limit for the grid changes a live-resize drag produces: the host re-lays out (and
/// re-sizes its PTYs) per message, so during the drag at most one per [`LIVE_RESIZE_GAP`]
/// goes out and the latest held one follows when the gap has passed or the drag ends. Outside a
/// drag every change goes out at once.
#[derive(Debug, Default)]
pub struct ResizeGate {
    last_sent: Option<Instant>,
    held: bool,
}

impl ResizeGate {
    fn due(&self, now: Instant, live: bool) -> bool {
        !live || self.last_sent.is_none_or(|t| now.saturating_duration_since(t) >= LIVE_RESIZE_GAP)
    }

    /// A new grid is ready: `true` to send it now, `false` when it is held for [`Self::poll`].
    pub fn admit(&mut self, now: Instant, live: bool) -> bool {
        let due = self.due(now, live);
        if due {
            self.last_sent = Some(now);
        }
        self.held = !due;
        due
    }

    /// `true` when a held grid is due now (the gap passed, or the drag ended).
    pub fn poll(&mut self, now: Instant, live: bool) -> bool {
        if !self.held || !self.due(now, live) {
            return false;
        }
        self.held = false;
        self.last_sent = Some(now);
        true
    }

    /// Whether a grid change is waiting to be sent.
    pub fn is_holding(&self) -> bool {
        self.held
    }
}

/// The grid messages to send after one re-measure: `sized` is what [`MacGeometry::set_view`]
/// produced ([`ViewChange::Resized`]); `live` is whether a resize drag is in progress.
pub fn gate_resize(geo: &MacGeometry, gate: &mut ResizeGate, sized: Vec<FromWindow>, now: Instant, live: bool) -> Vec<FromWindow> {
    if !sized.is_empty() {
        return if gate.admit(now, live) { sized } else { Vec::new() };
    }
    if gate.poll(now, live) { vec![geo.resize_event()] } else { Vec::new() }
}

/// Builds the frame the canvas paints: the composed grid at the window's cell size, the pixel
/// surfaces and smooth-scroll hints (11d), then the notice line on top (shared paint rules from [`crate::thin::gui_paint`]).
pub fn compose_frame(snap: &GridSnapshot, geo: &MacGeometry, defaults: GuiDefaults, surfaces: &GuiSurfaces, notice: Option<&str>, out: &mut GuiFrameSurface) {
    let (cw, ch) = geo.cell;
    grid_to_surface(snap, cw, ch, geo.font_pt(), defaults, out);
    surfaces.push_textures(cw, ch, &mut out.images);
    surfaces.apply_scroll(out);
    if let Some(n) = notice {
        overlay_notice(out, n, defaults);
    }
}

#[cfg(test)]
#[path = "mac_core_tests.rs"]
mod tests;
