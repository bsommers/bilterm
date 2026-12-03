//! Client side of the pixel sideband (thin-client plan PR 9): keeps the pixels the host sent as
//! `Surfaces` and paints them on the real terminal with the Kitty Graphics Protocol, over the
//! half-block cells the composed frame already shows. Anything this terminal cannot do (no kitty
//! graphics, a surface off-screen, a malformed frame) leaves those half-block cells as the
//! picture: degrade, never crash.

use std::collections::BTreeMap;
use std::io::{self, Write};

use crate::attach::sideband::{validate_surfaces, SurfaceItem};
use crate::ui::pixel_canvas::wrap_tmux_dcs_passthrough;
use crate::ui::tui_media_gfx::encode::write_kitty_chunked_rgba;

struct Cached {
    rev: u64,
    w: u16,
    h: u16,
    rgba: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Want {
    id: u32,
    rev: u64,
    rect: (u16, u16, u16, u16),
}

#[derive(Default)]
pub struct SurfaceView {
    enabled: bool,
    inside_tmux: bool,
    cache: BTreeMap<u32, Cached>,
    want: Vec<Want>,
    shown: BTreeMap<u32, Want>,
}

impl SurfaceView {
    /// `enabled` only when this terminal was opted in to kitty graphics (`BILTERM_BROWSER_GFX`).
    pub fn new(enabled: bool, inside_tmux: bool) -> Self {
        Self { enabled, inside_tmux, ..Self::default() }
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    /// Applies one `Surfaces` message. A malformed one is refused whole (the previous placements
    /// stay) and reported as `Err` so the caller can note it; it never panics or allocates beyond
    /// the validated caps.
    pub fn apply(&mut self, screen_cols: u16, screen_rows: u16, items: &[SurfaceItem]) -> Result<(), String> {
        if !self.enabled {
            return Ok(());
        }
        validate_surfaces(screen_cols, screen_rows, items).map_err(|e| e.to_string())?;
        let mut decoded: Vec<(u32, Cached)> = Vec::new();
        for it in items {
            if let Some(rgba) = it.decode_rgba().map_err(|e| e.to_string())? {
                decoded.push((it.id, Cached { rev: it.rev, w: it.px_w, h: it.px_h, rgba }));
            }
        }
        self.cache.extend(decoded);
        let mut want = Vec::with_capacity(items.len());
        for it in items {
            match self.cache.get(&it.id) {
                Some(c) if c.rev == it.rev && (c.w, c.h) == (it.px_w, it.px_h) => want.push(Want { id: it.id, rev: it.rev, rect: (it.col, it.row, it.cols, it.rows) }),
                _ => {} // pixels we never received (a resync is on its way): leave the cells
            }
        }
        // Only listed ids stay cached: the cache is bounded by the per-frame caps, never grows.
        self.cache.retain(|id, _| want.iter().any(|w| w.id == *id));
        self.want = want;
        Ok(())
    }

    /// The terminal was cleared or resized behind our back: forget what is shown (deleting it) so
    /// the next `render` paints everything again.
    pub fn invalidate<W: Write>(&mut self, out: &mut W) -> io::Result<()> {
        let old = std::mem::take(&mut self.shown);
        for id in old.keys() {
            self.delete(out, *id)?;
        }
        out.flush()
    }

    /// Paints the difference between what is wanted and what is shown. `visible` is false while
    /// a notice overlay covers the screen; surfaces beyond `term` (cols, rows) are skipped.
    pub fn render<W: Write>(&mut self, out: &mut W, visible: bool, term: (u16, u16)) -> io::Result<()> {
        if !self.enabled {
            return Ok(());
        }
        let fits = |w: &Want| u32::from(w.rect.0) + u32::from(w.rect.2) <= u32::from(term.0) && u32::from(w.rect.1) + u32::from(w.rect.3) <= u32::from(term.1);
        let desired: Vec<Want> = if visible { self.want.iter().copied().filter(fits).collect() } else { Vec::new() };
        let mut wrote = false;
        let stale: Vec<u32> = self
            .shown
            .iter()
            .filter(|(id, s)| desired.iter().find(|d| d.id == **id).is_none_or(|d| d.rect != s.rect))
            .map(|(id, _)| *id)
            .collect();
        for id in stale {
            self.shown.remove(&id);
            self.delete(out, id)?;
            wrote = true;
        }
        let mut saved = false;
        for d in desired {
            if self.shown.get(&d.id) == Some(&d) {
                continue;
            }
            let Some(c) = self.cache.get(&d.id) else { continue };
            if !saved {
                out.write_all(b"\x1b7")?;
                saved = true;
            }
            write!(out, "\x1b[{};{}H", u32::from(d.rect.1) + 1, u32::from(d.rect.0) + 1)?;
            write_kitty_chunked_rgba(out, d.id, c.w, c.h, d.rect.2, d.rect.3, &c.rgba, self.inside_tmux)?;
            self.shown.insert(d.id, d);
            wrote = true;
        }
        if saved {
            out.write_all(b"\x1b8")?;
        }
        if wrote {
            out.flush()?;
        }
        Ok(())
    }

    /// Removes every image this view put on the terminal (exit, host gone for good).
    pub fn clear_all<W: Write>(&mut self, out: &mut W) -> io::Result<()> {
        self.want.clear();
        self.invalidate(out)
    }

    fn delete<W: Write>(&self, out: &mut W, id: u32) -> io::Result<()> {
        let del = format!("\x1b_Ga=d,d=i,i={id},q=2\x1b\\");
        out.write_all(if self.inside_tmux { wrap_tmux_dcs_passthrough(&del) } else { del }.as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::attach::limits::{MAX_SURFACES, MAX_SURFACE_RGBA_BYTES};
    use crate::ui::pixel_canvas::base64_encode;

    fn item(id: u32, rev: u64, rect: (u16, u16, u16, u16), px: (u16, u16), with_data: bool) -> SurfaceItem {
        let data = with_data.then(|| base64_encode(&vec![200u8; usize::from(px.0) * usize::from(px.1) * 4]));
        SurfaceItem { id, rev, col: rect.0, row: rect.1, cols: rect.2, rows: rect.3, px_w: px.0, px_h: px.1, data_b64: data }
    }

    fn text(out: &[u8]) -> String {
        String::from_utf8_lossy(out).into_owned()
    }

    #[test]
    fn paints_once_then_only_changes_and_cleans_up() {
        let mut v = SurfaceView::new(true, false);
        v.apply(80, 24, &[item(7, 1, (2, 3, 10, 5), (4, 4), true)]).unwrap();
        let mut out = Vec::new();
        v.render(&mut out, true, (80, 24)).unwrap();
        let t = text(&out);
        assert!(t.starts_with("\x1b7\x1b[4;3H\x1b_Ga=T,f=32,s=4,v=4,c=10,r=5,i=7,"), "{t:?}");
        assert!(t.ends_with("\x1b8"));
        out.clear();
        v.render(&mut out, true, (80, 24)).unwrap();
        assert!(out.is_empty(), "unchanged: nothing written");
        // Same pixels moved: delete then paint at the new spot, from the cache (no data resent).
        v.apply(80, 24, &[item(7, 1, (20, 3, 10, 5), (4, 4), false)]).unwrap();
        v.render(&mut out, true, (80, 24)).unwrap();
        let t = text(&out);
        assert!(t.contains("a=d,d=i,i=7") && t.contains("\x1b[4;21H"), "{t:?}");
        // Gone from the list: deleted.
        out.clear();
        v.apply(80, 24, &[]).unwrap();
        v.render(&mut out, true, (80, 24)).unwrap();
        assert!(text(&out).contains("a=d,d=i,i=7"));
    }

    #[test]
    fn hidden_notice_small_terminal_and_unknown_pixels_degrade_to_cells() {
        let mut v = SurfaceView::new(true, false);
        v.apply(80, 24, &[item(1, 1, (0, 0, 10, 5), (4, 4), true), item(2, 9, (0, 6, 10, 5), (4, 4), false)]).unwrap();
        let mut out = Vec::new();
        v.render(&mut out, true, (80, 24)).unwrap();
        let t = text(&out);
        assert!(t.contains("i=1,") && !t.contains("i=2,"), "item 2 has no pixels yet: left as cells");
        out.clear();
        v.render(&mut out, false, (80, 24)).unwrap();
        assert!(text(&out).contains("a=d,d=i,i=1"), "hidden under a notice");
        out.clear();
        v.render(&mut out, true, (8, 3)).unwrap();
        assert!(out.is_empty(), "off a small terminal: nothing painted");
    }

    #[test]
    fn disabled_view_ignores_everything_and_malformed_frames_are_refused() {
        let mut off = SurfaceView::new(false, false);
        off.apply(80, 24, &[item(1, 1, (0, 0, 1, 1), (1, 1), true)]).unwrap();
        let mut out = Vec::new();
        off.render(&mut out, true, (80, 24)).unwrap();
        assert!(out.is_empty());
        let mut v = SurfaceView::new(true, true);
        v.apply(80, 24, &[item(1, 1, (0, 0, 4, 2), (2, 2), true)]).unwrap();
        // Out-of-screen rect, absurd pixel size, wrong data length, too many items, bad base64: all refused, state kept.
        let bad = [
            item(1, 2, (79, 0, 4, 2), (2, 2), true),
            SurfaceItem { px_w: 5000, ..item(1, 2, (0, 0, 4, 2), (2, 2), false) },
            SurfaceItem { data_b64: Some(base64_encode(&[1, 2, 3, 4])), ..item(1, 2, (0, 0, 4, 2), (2, 2), false) },
            SurfaceItem { data_b64: Some("!!!!".into()), ..item(1, 2, (0, 0, 4, 2), (2, 2), false) },
        ];
        for b in bad {
            assert!(v.apply(80, 24, &[b]).is_err());
        }
        let many: Vec<SurfaceItem> = (0..=MAX_SURFACES as u32).map(|i| item(i, 1, (0, 0, 1, 1), (1, 1), false)).collect();
        assert!(v.apply(80, 24, &many).is_err());
        let dup = [item(3, 1, (0, 0, 1, 1), (1, 1), false), item(3, 1, (1, 0, 1, 1), (1, 1), false)];
        assert!(v.apply(80, 24, &dup).is_err());
        let huge = SurfaceItem { px_w: 512, px_h: 512, ..item(5, 1, (0, 0, 1, 1), (1, 1), false) };
        assert!(512usize * 512 * 4 == MAX_SURFACE_RGBA_BYTES && v.apply(80, 24, &[huge]).is_ok(), "exactly the cap is allowed");
        let over = SurfaceItem { px_w: 513, px_h: 512, ..item(5, 1, (0, 0, 1, 1), (1, 1), false) };
        assert!(v.apply(80, 24, &[over]).is_err());
        v.apply(80, 24, &[item(1, 1, (0, 0, 4, 2), (2, 2), true)]).unwrap();
        let mut out = Vec::new();
        v.render(&mut out, true, (80, 24)).unwrap();
        assert!(text(&out).contains("\x1bPtmux;\x1b\x1b_Ga=T"), "tmux passthrough wrapping");
    }

    #[test]
    fn invalidate_deletes_and_repaints() {
        let mut v = SurfaceView::new(true, false);
        v.apply(80, 24, &[item(4, 1, (0, 0, 2, 2), (2, 2), true)]).unwrap();
        let mut out = Vec::new();
        v.render(&mut out, true, (80, 24)).unwrap();
        out.clear();
        v.invalidate(&mut out).unwrap();
        assert!(text(&out).contains("a=d,d=i,i=4"));
        out.clear();
        v.render(&mut out, true, (80, 24)).unwrap();
        assert!(text(&out).contains("i=4,"), "cache kept: repainted without a resend");
        out.clear();
        v.clear_all(&mut out).unwrap();
        assert!(text(&out).contains("a=d,d=i,i=4"));
    }
}
