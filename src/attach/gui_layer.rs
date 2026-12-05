//! GUI pixel sidebands (thin-client plan step 11d, `docs/plans/gui-thin-client-spike.md` 4.2,
//! 4.5-4.8): what a GUI-surface client gets on top of the composed cells and `Surfaces`.
//!
//! - `gui_pixels` capability: host-rendered pixel scenes (canvas scenes, Tektronix, the agents
//!   graph and Navigator icons) arrive as ordinary `Surfaces` items rendered at the client's own
//!   `ClientInfo` cell px, in the id ranges below. `HostMsg::GuiLayer` carries the overlay rects
//!   (per-cell occlusion: the client hides pane pixels only under an overlay, instead of the PR 9
//!   rule of hiding every surface while any overlay is up) and smooth-scroll hints.
//! - `font_notice` capability: `HostMsg::FontNotice` when `:font` / `:fontsize` changed at the host
//!   (fonts are client-owned in thin mode, decision 4: the client applies it locally).
//!
//! Pure data, validation and the per-client state machine; every count that crosses the wire is
//! capped via `limits` before it is used.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::limits::{MAX_FONT_FAMILY_BYTES, MAX_GUI_OVERLAYS, MAX_GUI_SCROLL_HINTS};
use super::msg::{HostMsg, MsgError};
use super::sideband::SurfaceSet;

/// Capability: the client paints host-rendered GUI pixel scenes at its cell px and honours
/// `GuiLayer` (needs `surfaces`; only served to `ClientInfo.surface = gui` clients).
pub const CAP_GUI_PIXELS: &str = "gui_pixels";
/// Capability: the client applies `FontNotice` locally (needs `compose`).
pub const CAP_FONT_NOTICE: &str = "font_notice";

/// Surface ids of host-rendered pane scenes (canvas scene + Tektronix): `base | pane id`.
pub const GUI_SCENE_ID_BASE: u32 = 0x5000_0000;
/// Surface ids of the agents window textures (graph, Navigator icons): `base + texture offset`.
/// These sit above overlays (they are drawn inside one) and are never clipped by `GuiLayer`.
pub const GUI_TOP_ID_BASE: u32 = 0x6000_0000;
const ID_SPAN: u32 = 0x1000_0000;

/// `true` for surfaces drawn above overlay panels (not clipped by the overlay rects).
pub fn is_top_layer(id: u32) -> bool {
    (GUI_TOP_ID_BASE..GUI_TOP_ID_BASE + ID_SPAN).contains(&id)
}

/// A rectangle of cells on the composed screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CellRect {
    pub col: u16,
    pub row: u16,
    pub cols: u16,
    pub rows: u16,
}

impl CellRect {
    pub fn contains(&self, col: u16, row: u16) -> bool {
        col >= self.col && row >= self.row && u32::from(col) < u32::from(self.col) + u32::from(self.cols) && u32::from(row) < u32::from(self.row) + u32::from(self.rows)
    }

    fn fits(&self, screen_cols: u16, screen_rows: u16) -> bool {
        self.cols >= 1 && self.rows >= 1 && u32::from(self.col) + u32::from(self.cols) <= u32::from(screen_cols) && u32::from(self.row) + u32::from(self.rows) <= u32::from(screen_rows)
    }
}

impl From<ratatui::layout::Rect> for CellRect {
    fn from(r: ratatui::layout::Rect) -> Self {
        Self { col: r.x, row: r.y, cols: r.width, rows: r.height }
    }
}

/// Smooth (sub-cell) scroll of the cells in `rect`: they are drawn `phase_milli / 1000` of a cell
/// lower (negative: higher), so the client scales it by its own cell height.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScrollHint {
    pub rect: CellRect,
    pub phase_milli: i16,
}

/// Bounds-checks a `GuiLayer` payload (counts, every rect on screen, phases within one cell).
pub fn validate_gui_layer(screen_cols: u16, screen_rows: u16, overlays: &[CellRect], scroll: &[ScrollHint]) -> Result<(), MsgError> {
    if overlays.len() > MAX_GUI_OVERLAYS || scroll.len() > MAX_GUI_SCROLL_HINTS {
        return Err(MsgError::Invalid("gui layer count"));
    }
    if !overlays.iter().all(|r| r.fits(screen_cols, screen_rows)) || !scroll.iter().all(|s| s.rect.fits(screen_cols, screen_rows)) {
        return Err(MsgError::Invalid("gui layer geometry"));
    }
    if scroll.iter().any(|s| !(-1000..=1000).contains(&s.phase_milli)) {
        return Err(MsgError::Invalid("gui scroll phase"));
    }
    Ok(())
}

/// Host font settings a GUI client mirrors (decision 4: the client owns its font).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FontNotice {
    /// Font family the host now uses (empty: the default family).
    pub family: String,
    /// Base size in points (`font_size_pt`).
    pub size_pt: u16,
    /// Zoom in percent (`font_scale_pct`, what `:fontsize +/-/reset` changes).
    pub scale_pct: u16,
}

impl FontNotice {
    /// Refuses absurd sizes and family names that are too long or carry control characters.
    pub fn validate(&self) -> Result<(), MsgError> {
        if self.family.len() > MAX_FONT_FAMILY_BYTES || self.family.chars().any(char::is_control) {
            return Err(MsgError::Invalid("font family"));
        }
        if !(1..=512).contains(&self.size_pt) || !(10..=1000).contains(&self.scale_pct) {
            return Err(MsgError::Invalid("font size"));
        }
        Ok(())
    }
}

/// One tick of GUI pixel state the host publishes for `gui_pixels` clients.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GuiPixelSet {
    pub cols: u16,
    pub rows: u16,
    pub overlays: Vec<CellRect>,
    pub scroll: Vec<ScrollHint>,
    /// The complete surface list per distinct client cell px (shared surfaces, unblocked, plus the
    /// scenes and agents textures rendered at that px).
    pub by_px: BTreeMap<(u16, u16), Arc<SurfaceSet>>,
    /// Clients served from `by_px`, with their cell px. Anyone else gets the shared `Surfaces`.
    pub clients: BTreeMap<u64, (u16, u16)>,
}

impl GuiPixelSet {
    /// The surface list for `client`, `None` when it is not a served `gui_pixels` client.
    pub fn set_for(&self, client: u64) -> Option<&SurfaceSet> {
        self.clients.get(&client).and_then(|px| self.by_px.get(px)).map(|s| &**s)
    }

    /// `true` when publishing `b` instead of `a` changes nothing a client would see.
    pub fn same(a: Option<&Self>, b: Option<&Self>) -> bool {
        match (a, b) {
            (None, None) => true,
            (Some(a), Some(b)) => {
                (a.cols, a.rows, &a.overlays, &a.scroll, &a.clients) == (b.cols, b.rows, &b.overlays, &b.scroll, &b.clients)
                    && a.by_px.len() == b.by_px.len()
                    && a.by_px.iter().zip(&b.by_px).all(|((ka, sa), (kb, sb))| ka == kb && SurfaceSet::same_placements(Some(sa), Some(sb)))
            }
            _ => false,
        }
    }
}

/// Per-client `GuiLayer` state on the host: sends a new message only when it changed.
#[derive(Default)]
pub struct GuiLayerSync {
    last: Option<(u16, u16, Vec<CellRect>, Vec<ScrollHint>)>,
}

impl GuiLayerSync {
    /// Forgets what was sent (the queued frames were dropped): the next `next` resends.
    pub fn reset(&mut self) {
        self.last = None;
    }

    /// The `GuiLayer` this client is owed for `set` (`None` = not served: an empty layer).
    pub fn next(&mut self, set: Option<&GuiPixelSet>, client: u64) -> Option<HostMsg> {
        let want = match set.filter(|s| s.clients.contains_key(&client)) {
            Some(s) => (s.cols, s.rows, s.overlays.clone(), s.scroll.clone()),
            None => match &self.last {
                // Not served (any more): clear what the client holds, once.
                Some((c, r, o, s)) if !o.is_empty() || !s.is_empty() => (*c, *r, Vec::new(), Vec::new()),
                _ => return None,
            },
        };
        if self.last.as_ref() == Some(&want) {
            return None;
        }
        self.last = Some(want.clone());
        let (screen_cols, screen_rows, overlays, scroll) = want;
        Some(HostMsg::GuiLayer { screen_cols, screen_rows, overlays, scroll })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::attach::sideband::HostSurface;

    fn r(col: u16, row: u16, cols: u16, rows: u16) -> CellRect {
        CellRect { col, row, cols, rows }
    }

    #[test]
    fn layer_validation_bounds_counts_geometry_and_phase() {
        let hint = |rect, phase_milli| ScrollHint { rect, phase_milli };
        assert!(validate_gui_layer(10, 4, &[r(0, 0, 10, 4)], &[hint(r(9, 3, 1, 1), -1000)]).is_ok());
        assert!(validate_gui_layer(10, 4, &[r(5, 0, 6, 1)], &[]).is_err(), "off the right edge");
        assert!(validate_gui_layer(10, 4, &[r(0, 0, 0, 1)], &[]).is_err(), "empty rect");
        assert!(validate_gui_layer(10, 4, &[], &[hint(r(0, 0, 1, 1), 1001)]).is_err(), "more than a cell");
        assert!(validate_gui_layer(u16::MAX, u16::MAX, &[r(u16::MAX, 0, u16::MAX, 1)], &[]).is_err(), "no overflow");
        let many = vec![r(0, 0, 1, 1); MAX_GUI_OVERLAYS + 1];
        assert!(validate_gui_layer(10, 4, &many, &[]).is_err());
        let hints = vec![hint(r(0, 0, 1, 1), 0); MAX_GUI_SCROLL_HINTS + 1];
        assert!(validate_gui_layer(10, 4, &[], &hints).is_err());
        assert!(r(2, 1, 3, 2).contains(4, 2) && !r(2, 1, 3, 2).contains(5, 2) && !r(2, 1, 3, 2).contains(2, 3));
    }

    #[test]
    fn font_notice_validation_refuses_control_characters_and_absurd_sizes() {
        let f = |family: &str, size_pt, scale_pct| FontNotice { family: family.into(), size_pt, scale_pct };
        assert!(f("IBM Plex Mono", 12, 100).validate().is_ok());
        assert!(f("", 12, 100).validate().is_ok(), "empty = default family");
        assert!(f("a\u{1b}[2J", 12, 100).validate().is_err());
        assert!(f(&"x".repeat(MAX_FONT_FAMILY_BYTES + 1), 12, 100).validate().is_err());
        assert!(f("m", 0, 100).validate().is_err() && f("m", 12, 5000).validate().is_err());
    }

    fn set(px: (u16, u16), id: u32) -> GuiPixelSet {
        let s = HostSurface { id, rev: 1, col: 0, row: 0, cols: 1, rows: 1, px_w: 1, px_h: 1, rgba: Arc::new(vec![0; 4]) };
        GuiPixelSet {
            cols: 10,
            rows: 4,
            overlays: vec![r(1, 1, 2, 2)],
            scroll: vec![],
            by_px: [(px, Arc::new(SurfaceSet { cols: 10, rows: 4, items: vec![s] }))].into(),
            clients: [(7, px)].into(),
        }
    }

    #[test]
    fn pixel_set_routes_by_client_and_compares_placements_only() {
        let a = set((8, 16), GUI_SCENE_ID_BASE);
        assert!(a.set_for(7).is_some() && a.set_for(8).is_none());
        assert!(GuiPixelSet::same(Some(&a), Some(&set((8, 16), GUI_SCENE_ID_BASE))));
        assert!(!GuiPixelSet::same(Some(&a), Some(&set((9, 18), GUI_SCENE_ID_BASE))));
        assert!(!GuiPixelSet::same(Some(&a), None) && GuiPixelSet::same(None, None));
        assert!(is_top_layer(GUI_TOP_ID_BASE) && !is_top_layer(GUI_SCENE_ID_BASE) && !is_top_layer(GUI_TOP_ID_BASE + ID_SPAN));
    }

    #[test]
    fn layer_sync_sends_changes_once_clears_when_unserved_and_resends_after_reset() {
        let mut sync = GuiLayerSync::default();
        let a = set((8, 16), 1);
        assert!(sync.next(Some(&a), 99).is_none(), "never served: nothing");
        let m = sync.next(Some(&a), 7).unwrap();
        assert_eq!(m, HostMsg::GuiLayer { screen_cols: 10, screen_rows: 4, overlays: vec![r(1, 1, 2, 2)], scroll: vec![] });
        assert!(sync.next(Some(&a), 7).is_none(), "unchanged");
        sync.reset();
        assert!(sync.next(Some(&a), 7).is_some(), "resent after the queue was dropped");
        assert_eq!(sync.next(None, 7), Some(HostMsg::GuiLayer { screen_cols: 10, screen_rows: 4, overlays: vec![], scroll: vec![] }), "cleared once");
        assert!(sync.next(None, 7).is_none());
    }
}
