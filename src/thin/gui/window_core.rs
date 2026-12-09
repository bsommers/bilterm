//! Platform-neutral parts of the GUI thin client's window (plan step 11e): the wake pipe that
//! lets a window block on its display connection and the session channel together, client-local
//! font zoom (plan decision 4: zoom keys never reach the host), DPI-aware font metrics, the
//! cell grid for a window size, and the opt-in text dump end-to-end tests read.

use std::io::{ErrorKind, Read, Write};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

use crate::vt::snapshot::GridSnapshot;

/// Session-side end of the wake pipe: one byte per wake, never blocks (a full pipe already wakes).
#[derive(Debug)]
pub struct Waker(UnixStream);

impl Waker {
    pub fn wake(&self) {
        let _ = (&self.0).write(&[1]);
    }
}

/// Window-side end: poll its fd for readability, then [`WakeRx::drain`] and read the channel.
#[derive(Debug)]
pub struct WakeRx(UnixStream);

impl WakeRx {
    /// Empties the pipe; `true` if the peer is gone (the session ended).
    pub fn drain(&self) -> bool {
        let mut buf = [0u8; 64];
        loop {
            match (&self.0).read(&mut buf) {
                Ok(0) => return true,
                Ok(_) => {}
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(_) => return false,
            }
        }
    }
}

impl AsRawFd for WakeRx {
    fn as_raw_fd(&self) -> RawFd {
        self.0.as_raw_fd()
    }
}

/// A connected, non-blocking wake pipe.
pub fn wake_pair() -> std::io::Result<(Waker, WakeRx)> {
    let (a, b) = UnixStream::pair()?;
    a.set_nonblocking(true)?;
    b.set_nonblocking(true)?;
    Ok((Waker(a), WakeRx(b)))
}

/// What became readable in [`wait_readable`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Ready {
    pub display: bool,
    pub wake: bool,
}

/// Blocks until the display connection or the wake pipe is readable (or `timeout_ms` passes;
/// `-1` waits forever). `EINTR` counts as a spurious wake.
pub fn wait_readable(display_fd: RawFd, wake_fd: RawFd, timeout_ms: i32) -> Ready {
    let mut fds = [
        libc::pollfd { fd: display_fd, events: libc::POLLIN, revents: 0 },
        libc::pollfd { fd: wake_fd, events: libc::POLLIN, revents: 0 },
    ];
    // SAFETY: `fds` is a live, writable array and the count passed is exactly its length.
    let n = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, timeout_ms) };
    if n <= 0 {
        return Ready::default();
    }
    let hit = |p: &libc::pollfd| p.revents & (libc::POLLIN | libc::POLLHUP | libc::POLLERR) != 0;
    Ready { display: hit(&fds[0]), wake: hit(&fds[1]) }
}

/// A client-local font zoom step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ZoomStep {
    In,
    Out,
    Reset,
}

/// The zoom chords the in-process GUI binds (`Ctrl+=`/`Ctrl++`, `Ctrl+-`/`Ctrl+_`, `Ctrl+0`):
/// the thin GUI handles them itself, so they never reach the host.
pub fn zoom_key(k: &KeyEvent) -> Option<ZoomStep> {
    if k.kind == KeyEventKind::Release || !k.modifiers.contains(KeyModifiers::CONTROL) || k.modifiers.intersects(KeyModifiers::ALT | KeyModifiers::SUPER) {
        return None;
    }
    match k.code {
        KeyCode::Char('+' | '=') => Some(ZoomStep::In),
        KeyCode::Char('-' | '_' | '\x1f') => Some(ZoomStep::Out),
        KeyCode::Char('0' | ')') => Some(ZoomStep::Reset),
        _ => None,
    }
}

/// `Ctrl+wheel` zooms the window's font (per-panel scale is dropped for v1, plan decision 2).
pub fn zoom_wheel(mods: KeyModifiers, up: bool) -> Option<ZoomStep> {
    (mods.contains(KeyModifiers::CONTROL) && !mods.intersects(KeyModifiers::ALT | KeyModifiers::SUPER)).then_some(if up { ZoomStep::In } else { ZoomStep::Out })
}

/// The window's font zoom, a percentage of the configured size; same steps and bounds as the
/// in-process `:fontsize` (10 %, 50..=300 %).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClientZoom {
    pub pct: u16,
}

impl Default for ClientZoom {
    fn default() -> Self {
        Self { pct: 100 }
    }
}

impl ClientZoom {
    pub const MIN: u16 = 50;
    pub const MAX: u16 = 300;

    /// Starts at the configured scale (`font_scale_pct`).
    pub fn from_pct(pct: u16) -> Self {
        Self { pct: pct.clamp(Self::MIN, Self::MAX) }
    }

    /// Applies a step; `true` if the zoom changed.
    pub fn apply(&mut self, step: ZoomStep) -> bool {
        let next = match step {
            ZoomStep::In => self.pct.saturating_add(10),
            ZoomStep::Out => self.pct.saturating_sub(10),
            ZoomStep::Reset => 100,
        }
        .clamp(Self::MIN, Self::MAX);
        std::mem::replace(&mut self.pct, next) != next
    }

    /// The point size to rasterize at for a configured base size (6..=72 like the config).
    pub fn size_pt(&self, base_pt: u16) -> u16 {
        ((u32::from(base_pt.clamp(6, 72)) * u32::from(self.pct) + 50) / 100).clamp(6, 72) as u16
    }
}

/// Applies a host `FontNotice` (11d, decision 4) to the window's font state: family (empty: the
/// default), base size and zoom. `true` when anything changed (re-measure the font then).
pub fn apply_font_notice(prefs: &mut crate::ui::gui_font::prefs::GuiFontPrefs, base_pt: &mut u16, zoom: &mut ClientZoom, f: &crate::attach::gui_layer::FontNotice) -> bool {
    let (family, pt, z) = (f.family.trim().to_string(), f.size_pt.clamp(6, 72), ClientZoom::from_pct(f.scale_pct));
    let changed = (prefs.family.as_str(), *base_pt, *zoom) != (family.as_str(), pt, z);
    prefs.family = family;
    *base_pt = pt;
    *zoom = z;
    changed
}

/// Default logical DPI when the display says nothing (X11's and Windows' 96).
pub const DEFAULT_DPI: u32 = 96;

/// Clamps a reported DPI to a sane range (72..=384, i.e. up to 4x).
pub fn clamp_dpi(dpi: u32) -> u32 {
    dpi.clamp(72, 384)
}

/// Parses an `Xft.dpi` resource value (`"96"`, `"144.0"`); `None` for garbage or non-positive.
pub fn parse_xft_dpi(raw: &str) -> Option<u32> {
    let v: f64 = raw.trim().parse().ok()?;
    (v.is_finite() && v >= 1.0).then(|| clamp_dpi(v.round() as u32))
}

/// Font pixel height for `pt` points at `dpi` (rounded; 11..=192 px).
pub fn font_px_height(pt: u16, dpi: u32) -> i32 {
    ((u32::from(pt) * clamp_dpi(dpi) + 36) / 72).clamp(11, 192) as i32
}

/// The cell grid that fits a window of `win_w` x `win_h` pixels (20..=500 x 6..=200 cells).
pub fn grid_for(win_w: u32, win_h: u32, cw: u16, ch: u16) -> (u16, u16) {
    let c = (win_w / u32::from(cw.max(1))).clamp(20, 500) as u16;
    let r = (win_h / u32::from(ch.max(1))).clamp(6, 200) as u16;
    (c, r)
}

/// The plain text of a composed grid, one line per row (trailing blanks trimmed).
pub fn grid_text(snap: &GridSnapshot) -> String {
    let mut out = String::new();
    for row in snap.grid_rows.iter().take(usize::from(snap.rows)) {
        let mut line = String::new();
        for c in row.cells.iter().take(usize::from(snap.cols)) {
            match c.width {
                0 => {}
                _ if c.grapheme.is_empty() => line.push(' '),
                _ => line.push_str(&c.grapheme),
            }
        }
        out.push_str(line.trim_end());
        out.push('\n');
    }
    out
}

/// Env var naming a file the window rewrites (`0600`, only on change) with the painted grid's
/// text: a test seam so end-to-end tests can see what a real window painted.
pub const TEXT_DUMP_ENV: &str = "BILTERM_THIN_GUI_TEXT_DUMP";

/// The opt-in painted-text dump ([`TEXT_DUMP_ENV`]).
#[derive(Debug, Default)]
pub struct TextDump {
    path: Option<PathBuf>,
    last: String,
}

impl TextDump {
    pub fn from_env() -> Self {
        Self { path: std::env::var_os(TEXT_DUMP_ENV).filter(|p| !p.is_empty()).map(PathBuf::from), last: String::new() }
    }

    pub fn enabled(&self) -> bool {
        self.path.is_some()
    }

    /// Writes the grid's text when it changed since the last write.
    pub fn record(&mut self, snap: &GridSnapshot, extra: &str) {
        let Some(path) = self.path.as_deref() else { return };
        let mut text = grid_text(snap);
        text.push_str(extra);
        if text != self.last && crate::secure_fs::write_private_file(path, text.as_bytes()).is_ok() {
            self.last = text;
        }
    }
}

#[cfg(test)]
#[path = "window_core_tests.rs"]
mod tests;
