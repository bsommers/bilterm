//! Tabbed workspace layout (`WorkspaceLayoutMode::Tabbed`): one window at a time filling the
//! workspace under a one-row tab bar (`ui/tab_bar.rs`).
//!
//! Unlike `:zoom` (a temporary maximize of the focused window that keeps the Tiled/Stacked layout
//! underneath and shows no other windows), Tabbed is a layout mode of its own: it is selected,
//! cycled, persisted and restored like `tiled` / `stacked`, and lists every window as a tab. The
//! tab order is the session's window order (`ordered_pane_ids`, `:window reorder`), the visible
//! tab is the focused (z-top) window, and hidden tabs keep running at the content size so
//! switching tabs never resizes a PTY.

use ratatui::layout::Rect;
use serde::{Deserialize, Deserializer};

use super::{WindowManager, WorkspaceLayoutMode};
use crate::pane::PaneId;

impl WorkspaceLayoutMode {
    /// Every mode, in `:layout cycle` order.
    pub const ALL: [Self; 3] = [Self::Tiled, Self::Stacked, Self::Tabbed];

    /// Canonical lowercase name (`:layout <name>`, RPC/MCP state, `default_layout_mode`).
    pub fn label(self) -> &'static str {
        match self {
            Self::Tiled => "tiled",
            Self::Stacked => "stacked",
            Self::Tabbed => "tabbed",
        }
    }

    /// Parses a user-facing name (case-insensitive, with the `:layout` aliases).
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "tile" | "tiled" | "tiles" | "split" | "splits" => Some(Self::Tiled),
            "stack" | "stacked" | "cascade" | "deck" | "float" | "floating" => Some(Self::Stacked),
            "tab" | "tabs" | "tabbed" => Some(Self::Tabbed),
            _ => None,
        }
    }

    /// The next mode in `:layout cycle` order.
    pub fn next(self) -> Self {
        let i = Self::ALL.iter().position(|m| *m == self).unwrap_or(0);
        Self::ALL[(i + 1) % Self::ALL.len()]
    }
}

/// Lenient on purpose: session files and transfer records written by any build (`"Tiled"`,
/// `"Stacked"`, `"Tabbed"`, any case) load, and a value this build does not know loads as `Tiled`
/// instead of failing the whole session restore.
impl<'de> Deserialize<'de> for WorkspaceLayoutMode {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Ok(Self::parse(&s).unwrap_or(Self::Tiled))
    }
}

impl WindowManager {
    /// True while the tabbed layout is active.
    pub fn is_tabbed(&self) -> bool {
        self.layout_mode == WorkspaceLayoutMode::Tabbed
    }

    /// The tab bar row for shell workspace `workspace`, when the tabbed layout shows one (not while
    /// a window is zoomed, in Zen, or when the area is too small to spare a row).
    pub fn tab_bar_rect(&self, workspace: Rect) -> Option<Rect> {
        if !self.is_tabbed()
            || self.effective_zoomed().is_some()
            || crate::ui::shell::effective_display_mode(&self.config) == crate::ui::design::DisplayMode::Zen
        {
            return None;
        }
        let area = self.effective_workspace_area(workspace);
        (area.height >= 3 && area.width >= 4).then(|| Rect::new(area.x, area.y, area.width, 1))
    }

    /// The tabbed arrangement of the (already effective) workspace `area`: the focused window
    /// fills everything below the tab bar row.
    pub(super) fn tabbed_rects(&self, area: Rect) -> Vec<(PaneId, Rect)> {
        let content = if area.height >= 3 {
            Rect::new(area.x, area.y + 1, area.width, area.height - 1)
        } else {
            area
        };
        vec![(self.active_pane_id(), content)]
    }

    /// Adds every hidden tab at the visible tab's rect so `resize_all` keeps all PTYs at the
    /// content size. Other layouts pass through unchanged.
    pub(super) fn with_hidden_tab_rects(&self, mut rects: Vec<(PaneId, Rect)>) -> Vec<(PaneId, Rect)> {
        if !self.is_tabbed() || rects.len() != 1 {
            return rects;
        }
        let (shown, rect) = rects[0];
        rects.extend(self.panes.keys().filter(|id| **id != shown).map(|id| (*id, rect)));
        rects
    }

    /// Tabs left to right: the session's window order (placeholders excluded).
    pub fn tab_order(&self) -> Vec<PaneId> {
        let mut ids = self.ordered_pane_ids();
        ids.retain(|id| !self.is_minimized(*id));
        ids
            .into_iter()
            .filter(|id| self.panes.get(id).is_some_and(|p| !p.empty_placeholder))
            .collect()
    }

    /// Focuses tab `n` (1-based, `:tab <n>`). Works in every layout (it focuses the window in that
    /// slot of the window order); the tabbed layout is where it reads as "switch tab".
    pub fn select_tab(&mut self, n: usize) -> Result<PaneId, String> {
        let ids = self.tab_order();
        let id = n
            .checked_sub(1)
            .and_then(|i| ids.get(i).copied())
            .ok_or_else(|| format!("No tab {n} (1..{})", ids.len()))?;
        self.focus_and_raise(id);
        Ok(id)
    }

    /// Moves focus `delta` tabs along the tab order, wrapping (`:tab next|prev`, `:deck`, `Tab`).
    pub(super) fn step_tab(&mut self, delta: isize) -> Option<PaneId> {
        let ids = self.tab_order();
        if ids.is_empty() {
            return None;
        }
        let cur = ids.iter().position(|id| *id == self.active_pane_id()).unwrap_or(0);
        let next = ids[(cur as isize + delta).rem_euclid(ids.len() as isize) as usize];
        self.focus_and_raise(next);
        Some(next)
    }

    /// Whether the Navigator pill bar shows for a viewport `height` rows tall. Hidden while the
    /// tabbed layout is active: its tab bar already lists the windows.
    pub fn shows_pill_bar(&self, height: u16) -> bool {
        !self.is_tabbed() && crate::ui::shell::wants_pill_bar(&self.config, self.panes.len(), height)
    }

    /// The fixed rows around the workspace for `area` (menubar / pills / key bar).
    pub fn shell_layout(&self, area: Rect) -> crate::ui::shell::ShellLayout {
        crate::ui::shell::ShellLayout::compute_with(area, &self.config, self.shows_pill_bar(area.height))
    }

    /// Applies `default_layout_mode` from the config (startup only; a restored session's saved
    /// layout overrides it afterwards). Unknown names are ignored.
    pub fn apply_default_layout_mode(&mut self) {
        if let Some(mode) = WorkspaceLayoutMode::parse(&self.config.default_layout_mode) {
            self.layout_mode = mode;
            self.reflow_default_viewport();
        }
    }
}

#[cfg(test)]
#[path = "tabbed_tests.rs"]
mod tests;
