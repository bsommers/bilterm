//! Control-plane side of the GUI pixel sidebands (thin-client plan step 11d): which GUI clients
//! get host-rendered pixels and at which cell px, one `SurfaceTracker` per distinct cell px, the
//! published [`GuiPixelSet`], and the `FontNotice` sent when `:font` / `:fontsize` change.

use std::collections::BTreeMap;
use std::time::Instant;

use ratatui::buffer::Cell;
use ratatui::layout::Rect;

use crate::attach::gui_layer::{FontNotice, GuiPixelSet, CAP_FONT_NOTICE, CAP_GUI_PIXELS};
use crate::attach::limits::{MAX_FONT_FAMILY_BYTES, MAX_GUI_PX_VARIANTS, MAX_SURFACES};
use crate::attach::sideband::{SurfaceSet, SurfaceTracker, CAP_SURFACES};
use crate::wm::host_view::HostView;
use crate::wm::WindowManager;

/// Who gets GUI pixels this tick.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct GuiPlan {
    /// Served clients and their cell px (only those whose px is one of `variants`).
    pub clients: BTreeMap<u64, (u16, u16)>,
    /// Distinct cell sizes to render for (at most `MAX_GUI_PX_VARIANTS`, in first-seen order).
    pub variants: Vec<(u16, u16)>,
    /// Every GUI client is served: the agents pass may clear the cells under its textures (a GUI
    /// client that does not paint them would see blank cells instead of the braille fallback).
    pub agents: bool,
}

impl GuiPlan {
    /// `gui` are the attached GUI `@screen` clients with their reported cell px; `capable` says
    /// whether one negotiated `gui_pixels` (and so `surfaces`).
    pub fn new(gui: &BTreeMap<u64, (u16, u16)>, capable: impl Fn(u64) -> bool) -> Self {
        let mut plan = Self::default();
        for (&id, &px) in gui {
            if !capable(id) || px.0 == 0 || px.1 == 0 {
                continue;
            }
            if !plan.variants.contains(&px) {
                if plan.variants.len() >= MAX_GUI_PX_VARIANTS {
                    continue;
                }
                plan.variants.push(px);
            }
            plan.clients.insert(id, px);
        }
        plan.agents = !gui.is_empty() && plan.clients.len() == gui.len();
        plan
    }

    /// The plan for the attached clients of `wm`'s registry.
    pub fn for_clients(wm: &WindowManager, gui: &BTreeMap<u64, (u16, u16)>) -> Self {
        let Some(reg) = wm.attach_registry() else { return Self::default() };
        let reg = reg.lock();
        Self::new(gui, |id| reg.client_has_cap(id, CAP_GUI_PIXELS) && reg.client_has_cap(id, CAP_SURFACES))
    }
}

#[derive(Default)]
pub(super) struct GuiPixelState {
    trackers: BTreeMap<(u16, u16), SurfaceTracker>,
    published: Option<GuiPixelSet>,
    font: Option<FontNotice>,
}

impl GuiPixelState {
    /// Renders the GUI-only pixels for every planned cell px and applies the agents pass's cell
    /// edits to `cells` (the GUI composed frame). Returns the GUI-only surface set per px.
    pub fn build(&mut self, view: &HostView<'_>, plan: &GuiPlan, cells: &mut Vec<Cell>, cols: u16, rows: u16, now: Instant) -> BTreeMap<(u16, u16), SurfaceSet> {
        let area = Rect::new(0, 0, cols, rows);
        let pristine = (plan.agents && plan.variants.len() > 1).then(|| cells.clone());
        let mut out = BTreeMap::new();
        for (i, &(cw, ch)) in plan.variants.iter().enumerate() {
            let mut cands = view.gui_scene_candidates(area, cw, ch);
            if plan.agents {
                match (i, &pristine) {
                    (0, _) | (_, None) => cands.extend(view.gui_agents_candidates(area, cw, ch, cells)),
                    (_, Some(p)) => cands.extend(view.gui_agents_candidates(area, cw, ch, &mut p.clone())),
                }
            }
            // GUI scenes go only to `gui_pixels` clients: the larger GUI per-surface caps apply.
            let tracker = self.trackers.entry((cw, ch)).or_insert_with(|| SurfaceTracker::with_limits(crate::attach::limits::SurfaceLimits::GUI));
            out.insert((cw, ch), tracker.build(cols, rows, cands, now));
        }
        self.trackers.retain(|px, _| plan.variants.contains(px));
        out
    }

    /// The set to publish: per px, the shared surfaces (`shared`, collected unblocked) then the
    /// GUI-only ones, capped at `MAX_SURFACES`; plus overlays and scroll hints. `None` when nobody
    /// is served.
    pub fn assemble(plan: &GuiPlan, view: &HostView<'_>, shared: Option<&SurfaceSet>, own: BTreeMap<(u16, u16), SurfaceSet>, cols: u16, rows: u16) -> Option<GuiPixelSet> {
        if plan.clients.is_empty() {
            return None;
        }
        let area = Rect::new(0, 0, cols, rows);
        let by_px = own
            .into_iter()
            .map(|(px, gui)| {
                let items = shared.map_or(&[][..], |s| &s.items[..]).iter().cloned().chain(gui.items).take(MAX_SURFACES).collect();
                (px, std::sync::Arc::new(SurfaceSet { cols, rows, items }))
            })
            .collect();
        Some(GuiPixelSet { cols, rows, overlays: view.gui_overlay_rects(area), scroll: view.gui_scroll_hints(area), by_px, clients: plan.clients.clone() })
    }

    /// Publishes `next` when a client would see a difference. Returns whether it did.
    pub fn publish(&mut self, hub: &crate::attach::hub::AttachHub, next: Option<GuiPixelSet>) -> bool {
        if next.is_none() {
            self.trackers.clear();
        }
        if GuiPixelSet::same(self.published.as_ref(), next.as_ref()) {
            return false;
        }
        hub.publish_gui_pixels(next.clone());
        self.published = next;
        true
    }

    /// `:font` / `:fontsize` changed the host font since the last call: the notice to send (the
    /// first call only records the state; a client starts from its own config).
    pub fn font_change(&mut self, wm: &WindowManager) -> Option<FontNotice> {
        let cur = font_notice_of(wm);
        let prev = self.font.replace(cur.clone());
        prev.is_some_and(|p| p != cur).then_some(cur)
    }
}

/// The host's current window font as a GUI client mirrors it.
pub fn font_notice_of(wm: &WindowManager) -> FontNotice {
    let cfg = wm.config();
    let mut family = cfg.font_family.trim().chars().filter(|c| !c.is_control()).collect::<String>();
    while family.len() > MAX_FONT_FAMILY_BYTES {
        family.pop();
    }
    FontNotice { family, size_pt: cfg.font_size_pt.clamp(1, 512), scale_pct: cfg.font_scale_pct.clamp(10, 1000) }
}

/// Clients of `ids` that negotiated `font_notice`.
pub(super) fn font_notice_clients(wm: &WindowManager, ids: impl Iterator<Item = u64>) -> Vec<u64> {
    let Some(reg) = wm.attach_registry() else { return Vec::new() };
    let reg = reg.lock();
    ids.filter(|id| reg.client_has_cap(*id, CAP_FONT_NOTICE)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_serves_capable_clients_and_bounds_distinct_cell_sizes() {
        let gui: BTreeMap<u64, (u16, u16)> = [(1, (8, 16)), (2, (8, 16)), (3, (9, 18)), (4, (10, 20)), (5, (11, 22)), (6, (12, 24)), (7, (0, 0))].into();
        let plan = GuiPlan::new(&gui, |id| id != 2);
        assert_eq!(plan.variants, vec![(8, 16), (9, 18), (10, 20), (11, 22)], "first-seen order, capped");
        assert!(plan.clients.contains_key(&1) && !plan.clients.contains_key(&2), "not capable: shared surfaces");
        assert!(!plan.clients.contains_key(&6), "past the variant cap");
        assert!(!plan.clients.contains_key(&7), "no cell px reported");
        assert!(!plan.agents, "not every GUI client is served");
        let all: BTreeMap<u64, (u16, u16)> = [(1, (8, 16)), (2, (9, 18))].into();
        let plan = GuiPlan::new(&all, |_| true);
        assert!(plan.agents && plan.clients.len() == 2);
        assert_eq!(GuiPlan::new(&BTreeMap::new(), |_| true), GuiPlan::default());
    }
}
