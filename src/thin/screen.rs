//! Client-side model of the composed `@screen` pane: the last full grid plus row deltas, the
//! window title that rides in the grid body, and the host notices (bell, clipboard, bye).

use serde_json::{Map, Value};

use crate::attach::compose::SCREEN_PANE;
use crate::attach::msg::{ByeReason, ErrorCode, HostMsg};
use crate::attach::wire_grid::{WireDelta, WireGrid};
use crate::vt::snapshot::GridSnapshot;

/// Longest window title forwarded to the terminal.
const MAX_TITLE_CHARS: usize = 200;

/// What the caller must do after [`Screen::apply`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Applied {
    Nothing,
    /// The grid changed: repaint, and `Ack{pane: SCREEN_PANE, seq}`.
    Frame { seq: u64 },
    Bell,
    /// Host `OSC 52` write: put `data_b64` into the clipboard `kind`.
    Clipboard { kind: String, data_b64: String },
    Bye(ByeReason),
    HostError(ErrorCode, String),
    /// Host pixel placements over the composed screen (`surfaces` capability).
    Surfaces { screen_cols: u16, screen_rows: u16, items: Vec<crate::attach::sideband::SurfaceItem> },
    /// Host `OpenUrl`: the user clicked a URL; open it here (after [`crate::url_open::validate_open_url`]).
    OpenUrl { url: String, browser: Option<String> },
    /// Host overlay rects and smooth-scroll hints (`gui_pixels`, 11d); not yet validated.
    GuiLayer { screen_cols: u16, screen_rows: u16, overlays: Vec<crate::attach::gui_layer::CellRect>, scroll: Vec<crate::attach::gui_layer::ScrollHint> },
    /// Host `:font` / `:fontsize` changed (`font_notice`, 11d); not yet validated.
    Font(crate::attach::gui_layer::FontNotice),
}

#[derive(Default)]
pub struct Screen {
    grid: Option<WireGrid>,
    generation: u64,
    snap: Option<GridSnapshot>,
    title: Option<String>,
    title_dirty: bool,
}

/// Control characters would let the host inject terminal escapes through the title.
pub fn clean_title(t: &str) -> String {
    t.chars().filter(|c| !c.is_control()).take(MAX_TITLE_CHARS).collect()
}

impl Screen {
    pub fn has_frame(&self) -> bool {
        self.grid.is_some()
    }

    /// Decoded grid for painting (cached until the next change).
    pub fn snapshot(&mut self) -> Option<&GridSnapshot> {
        if self.snap.is_none() {
            self.snap = self.grid.as_ref().and_then(|g| g.to_snapshot(self.generation).ok());
        }
        self.snap.as_ref()
    }

    /// The title if it changed since the last call.
    pub fn take_title(&mut self) -> Option<String> {
        if std::mem::take(&mut self.title_dirty) { self.title.clone() } else { None }
    }

    fn set_title(&mut self, body: &Map<String, Value>) {
        if let Some(t) = body.get("title").and_then(Value::as_str) {
            let t = clean_title(t);
            if self.title.as_deref() != Some(t.as_str()) {
                self.title = Some(t);
                self.title_dirty = true;
            }
        }
    }

    /// Applies one host message. A protocol violation (bad grid, delta on the wrong base) is an
    /// `Err`: the caller reconnects for a fresh snapshot.
    pub fn apply(&mut self, msg: HostMsg) -> Result<Applied, String> {
        Ok(match msg {
            HostMsg::Snapshot { pane, seq, generation, body } if pane == SCREEN_PANE => {
                let grid = WireGrid::from_body(&body).map_err(|e| e.to_string())?;
                let snap = grid.to_snapshot(generation).map_err(|e| e.to_string())?;
                self.grid = Some(grid);
                self.generation = generation;
                self.snap = Some(snap);
                self.set_title(&body);
                Applied::Frame { seq }
            }
            HostMsg::Delta { pane, base_gen, generation, seq, body } if pane == SCREEN_PANE => {
                let Some(grid) = self.grid.as_mut() else { return Err("delta before any snapshot".into()) };
                if self.generation != base_gen {
                    return Err(format!("delta base {base_gen} does not match generation {}", self.generation));
                }
                let d = WireDelta::from_body(&body).map_err(|e| e.to_string())?;
                grid.apply_delta(&d).map_err(|e| e.to_string())?;
                self.generation = generation;
                self.snap = None;
                self.set_title(&body);
                Applied::Frame { seq }
            }
            HostMsg::Bell { .. } => Applied::Bell,
            HostMsg::ClipboardSet { data_b64, kind, .. } => Applied::Clipboard { kind, data_b64 },
            HostMsg::Bye { reason } => Applied::Bye(reason),
            HostMsg::Error { code, message } => Applied::HostError(code, message),
            HostMsg::Surfaces { screen_cols, screen_rows, items } => Applied::Surfaces { screen_cols, screen_rows, items },
            HostMsg::OpenUrl { url, browser } => Applied::OpenUrl { url, browser },
            HostMsg::GuiLayer { screen_cols, screen_rows, overlays, scroll } => Applied::GuiLayer { screen_cols, screen_rows, overlays, scroll },
            HostMsg::FontNotice { family, size_pt, scale_pct } => Applied::Font(crate::attach::gui_layer::FontNotice { family, size_pt, scale_pct }),
            _ => Applied::Nothing,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid_of(text: &str) -> GridSnapshot {
        let mut g = GridSnapshot::empty(3, 12);
        for (i, ch) in text.chars().enumerate() {
            g.grid_rows[0].cells[i].grapheme = ch.to_string();
        }
        g
    }

    fn snapshot(seq: u64, generation: u64, text: &str, title: Option<&str>) -> HostMsg {
        let mut body = WireGrid::from(&grid_of(text)).to_body();
        if let Some(t) = title {
            body.insert("title".into(), t.into());
        }
        HostMsg::Snapshot { pane: SCREEN_PANE, seq, generation, body }
    }

    fn delta(seq: u64, base: u64, generation: u64, text: &str, title: Option<&str>) -> HostMsg {
        let g = grid_of(text);
        let mut body = WireDelta { rows: vec![(0, crate::attach::wire_grid::WireRow::from_row(&g.grid_rows[0]))], ..Default::default() }.to_body();
        if let Some(t) = title {
            body.insert("title".into(), t.into());
        }
        HostMsg::Delta { pane: SCREEN_PANE, base_gen: base, generation, seq, body }
    }

    fn row0(s: &mut Screen) -> String {
        s.snapshot().unwrap().row_text(0)
    }

    #[test]
    fn snapshot_then_delta_update_the_grid_and_ack() {
        let mut s = Screen::default();
        assert!(!s.has_frame());
        assert_eq!(s.apply(snapshot(1, 10, "hello", Some("one - bilterm"))).unwrap(), Applied::Frame { seq: 1 });
        assert_eq!(row0(&mut s), "hello");
        assert_eq!(s.take_title().as_deref(), Some("one - bilterm"));
        assert_eq!(s.take_title(), None, "title is reported once per change");
        assert_eq!(s.apply(delta(2, 10, 11, "world", None)).unwrap(), Applied::Frame { seq: 2 });
        assert_eq!(row0(&mut s), "world");
        assert_eq!(s.apply(delta(3, 11, 12, "world", Some("two"))).unwrap(), Applied::Frame { seq: 3 });
        assert_eq!(s.take_title().as_deref(), Some("two"));
        assert_eq!(s.apply(delta(4, 12, 13, "world", Some("two"))).unwrap(), Applied::Frame { seq: 4 });
        assert_eq!(s.take_title(), None, "an unchanged title is not re-sent to the terminal");
    }

    #[test]
    fn stale_or_orphan_deltas_are_errors_and_leave_the_grid_alone() {
        let mut s = Screen::default();
        assert!(s.apply(delta(1, 0, 1, "x", None)).is_err());
        s.apply(snapshot(1, 5, "keep", None)).unwrap();
        assert!(s.apply(delta(2, 4, 6, "bad", None)).is_err());
        assert_eq!(row0(&mut s), "keep");
    }

    #[test]
    fn titles_cannot_carry_terminal_escapes() {
        assert_eq!(clean_title("a\x1b]0;evil\x07b\n"), "a]0;evilb");
        assert_eq!(clean_title(&"x".repeat(1000)).len(), MAX_TITLE_CHARS);
    }

    #[test]
    fn host_notices_map_to_actions() {
        let mut s = Screen::default();
        assert_eq!(s.apply(HostMsg::Bell { pane: 0 }).unwrap(), Applied::Bell);
        assert_eq!(s.apply(HostMsg::ClipboardSet { pane: 0, data_b64: "aGk=".into(), kind: "c".into() }).unwrap(), Applied::Clipboard { kind: "c".into(), data_b64: "aGk=".into() });
        assert_eq!(s.apply(HostMsg::Bye { reason: ByeReason::ClientQuit }).unwrap(), Applied::Bye(ByeReason::ClientQuit));
        assert!(matches!(s.apply(HostMsg::Error { code: ErrorCode::RateLimited, message: "m".into() }).unwrap(), Applied::HostError(ErrorCode::RateLimited, _)));
        assert_eq!(s.apply(HostMsg::Pong { n: 1 }).unwrap(), Applied::Nothing);
        // A snapshot for some other pane is not the composed screen.
        let other = HostMsg::Snapshot { pane: 7, seq: 1, generation: 1, body: WireGrid::from(&grid_of("z")).to_body() };
        assert_eq!(s.apply(other).unwrap(), Applied::Nothing);
        assert!(!s.has_frame());
    }

    #[test]
    fn hostile_grid_dimensions_are_rejected() {
        let mut s = Screen::default();
        let mut body = WireGrid::from(&grid_of("a")).to_body();
        body.insert("cols".into(), 60000.into());
        assert!(s.apply(HostMsg::Snapshot { pane: 0, seq: 1, generation: 1, body }).is_err());
    }
}
