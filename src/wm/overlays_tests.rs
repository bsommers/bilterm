//! The registry stays complete: every side window and everything the workspace renderer draws is
//! claimed by an [`Overlay`].

use super::Overlay;
use crate::wm::keyboard_focus::KeyboardOwner;

/// The renderer entry points of each overlay. Exhaustive: a new variant does not compile without one.
const fn renderers(overlay: Overlay) -> &'static [&'static str] {
    match overlay {
        Overlay::Drawer => &["render_workspace_drawer"],
        Overlay::DrawerPreview => &["render_drawer_preview_overlay"],
        Overlay::TrayStrip => &["render_tray"],
        Overlay::QuickTerminal => &["render_quick_terminal"],
        Overlay::MenubarDropdown => &["render_menubar_dropdown"],
        Overlay::AgentsWindow => &["render_agents_window"],
        Overlay::AgentsList => &["render_agents_list"],
        Overlay::SessionMap => &["render_session_map"],
        Overlay::Fonts => &["render_fonts_window"],
        Overlay::Daemon => &["render_daemon_window"],
        Overlay::CommandWindow => &["render_command_window"],
        Overlay::Clipboard => &["render_clipboard_window"],
        Overlay::TrafficMonitor => &["render_traffic_monitor"],
        Overlay::GroupView => &["render_group_view"],
        Overlay::ScriptStudio => &["render_script_studio"],
        Overlay::AgentsHud => &["render_agents_hud"],
        Overlay::Modal => &[
            "render_inspector_modal",
            "render_version_modal",
            "render_help_modal",
            "render_palette_modal",
            "render_find_modal",
            "render_tmux_manager",
            "render_exit_guard_modal",
        ],
        Overlay::WhichKey => &["render_which_key"],
        Overlay::McpConsole => &["render_mcp_console_overlay"],
        Overlay::ContextMenu => &["render_standalone_context_menu"],
        Overlay::RenameDialog => &["render_rename_dialog"],
        Overlay::UrlMenu => &["render_url_menu"],
    }
}

/// Drawn by the workspace renderer but not an overlay over the panes.
const CHROME: [&str; 14] = [
    "render_tab_bar",                // tab strip chrome, its own mouse handler
    "render_left_attention_beacon",  // decoration, takes no input
    "render_window_drag",            // drop zones; the running window drag owns the pointer
    "render_navigator",              // top bar, outside the workspace
    "render_top_menubar",            // top bar, outside the workspace
    "render_dos_fkey_bar",           // bottom bar, outside the workspace
    "render_top_bar",                // workspace top bar chrome
    "render_pane_frame_base",        // a pane's own frame, as are the next three
    "render_grip",
    "render_coord_badge_after",
    "render_pane_scrollbar",
    "render_liquid_ambient_halo",    // shadow/halo behind a pane
    "render_drop_shadow_styled",
    "render_lightcycles",            // decoration, takes no input
];

/// The `render_*` / `*Widget` names in the body of `WorkspaceWidget::render`, in source order.
fn drawn_by_the_workspace() -> Vec<&'static str> {
    let source = include_str!("../ui/mod.rs");
    let body = source.split_once("impl Widget for WorkspaceWidget").expect("workspace renderer").1;
    let body = body.split_once("\n}\n").expect("end of impl").0;
    body.lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .flat_map(|l| l.split(|c: char| !c.is_ascii_alphanumeric() && c != '_'))
        .filter(|w| w.starts_with("render_") || w.ends_with("Widget"))
        // The pane widget draws the panes themselves; `WorkspaceWidget` is the impl header.
        .filter(|w| !matches!(*w, "CompositePaneWidget" | "Widget"))
        .collect()
}

#[test]
fn everything_the_workspace_draws_is_a_registered_overlay_or_named_chrome() {
    let drawn = drawn_by_the_workspace();
    assert!(drawn.len() > 20, "the renderer was not parsed: {drawn:?}");
    let unclaimed: Vec<_> = drawn
        .iter()
        .filter(|name| !CHROME.contains(name) && !Overlay::ALL.iter().any(|&o| renderers(o).contains(name)))
        .collect();
    assert!(unclaimed.is_empty(), "drawn above the panes but not in the overlay registry: {unclaimed:?}");
}

#[test]
fn the_registry_order_is_the_draw_order() {
    let drawn = drawn_by_the_workspace();
    let at: Vec<(Overlay, usize)> = Overlay::ALL
        .iter()
        .map(|&o| {
            let first = renderers(o).iter().filter_map(|n| drawn.iter().position(|d| d == n)).min();
            (o, first.unwrap_or_else(|| panic!("{o:?} is registered but never drawn")))
        })
        .collect();
    assert!(at.windows(2).all(|w| w[0].1 < w[1].1), "registry order differs from draw order: {at:?}");
}

#[test]
fn every_keyboard_window_is_an_overlay() {
    for owner in KeyboardOwner::WINDOWS {
        assert!(Overlay::for_owner(owner).is_some(), "{owner:?}");
    }
    assert!(Overlay::for_owner(KeyboardOwner::Pane).is_none());
}
