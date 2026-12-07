//! Pane scrollbar bookkeeping on the `WindowManager` (see `crate::ui::pane_scrollbar`).

use crate::ui::pane_scrollbar::ScrollbarMode;
use crate::wm::WindowManager;

impl WindowManager {
    /// Refreshes every pane's cached scrollback row count for the scrollbar (run from
    /// `poll_all_ptys` on every loop tick). Returns `true` when a count changed, so the frame is redrawn.
    pub fn sync_scrollbar_rows(&mut self) -> bool {
        if self.config.scrollbar == ScrollbarMode::Off {
            return false;
        }
        let mut changed = false;
        for pane in self.panes.values_mut() {
            changed |= pane.refresh_scrollbar_rows();
        }
        changed
    }
}
