//! The overlay registry (`INPUT-C1`): everything drawn above the panes, listed once. Pointer
//! containment, window mouse dispatch and the GUI pane-pixel occlusion all read it.
//!
//! A new overlay must join [`Overlay`]: a new [`KeyboardOwner`] or [`Modal`] variant does not compile
//! until it is mapped here, and `overlays_tests` fails when the workspace renderer draws something
//! the registry does not claim.

use ratatui::layout::Rect;

use super::keyboard_focus::KeyboardOwner;
use super::{Modal, WindowManager};

/// Declares the enum and [`Overlay::ALL`] from one list, so a variant cannot be missing from it.
macro_rules! overlay_registry {
    ($($variant:ident),+ $(,)?) => {
        /// One surface drawn above the panes.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Overlay { $($variant),+ }

        impl Overlay {
            /// Every overlay, bottom to top: the order `WorkspaceWidget` draws them in.
            pub const ALL: &'static [Overlay] = &[$(Self::$variant),+];
        }
    };
}

overlay_registry! {
    Drawer, DrawerPreview, TrayStrip, QuickTerminal, MenubarDropdown, AgentsWindow, AgentsList,
    SessionMap, Fonts, Daemon, CommandWindow, Clipboard, TrafficMonitor, GroupView, ScriptStudio,
    AgentsHud, Modal, WhichKey, McpConsole, ContextMenu, RenameDialog, UrlMenu,
}

impl Overlay {
    /// Where the overlay is drawn on `screen`; `None` while it is closed.
    pub fn rect(self, wm: &WindowManager, screen: Rect) -> Option<Rect> {
        let ws = wm.shell_layout(screen).workspace;
        match self {
            Self::Drawer => wm.drawer_rect(ws),
            Self::DrawerPreview => wm.drawer_preview_rect(ws),
            Self::TrayStrip => wm.tray_strip_rect(ws),
            Self::QuickTerminal => wm.is_quick_terminal_visible().then(|| wm.quick_terminal().overlay_rect(ws)),
            Self::MenubarDropdown => {
                wm.menubar_open_category().map(|c| crate::ui::modals::menubar_dropdown_rect(c, ws))
            }
            Self::AgentsWindow => wm.agents_window_rect(ws),
            Self::AgentsList => wm.agents_list_rect(ws),
            Self::SessionMap => wm.session_map_rect(ws),
            Self::Fonts => wm.fonts_window_rect(ws),
            Self::Daemon => wm.daemon_window_rect(ws),
            Self::CommandWindow => wm.command_window_rect(ws),
            Self::Clipboard => wm.clipboard_window_rect(ws),
            Self::TrafficMonitor => wm.traffic_monitor_rect(ws),
            Self::GroupView => wm.group_view_rect(ws),
            Self::ScriptStudio => wm.script_studio_rect(ws),
            Self::AgentsHud => wm.agents_hud_rect(ws),
            Self::Modal => wm.active_modal_rect(ws),
            Self::WhichKey => crate::ui::which_key_ui::which_key_rect(wm, ws),
            Self::McpConsole => wm.mcp_console().panel_rect(ws),
            Self::ContextMenu => {
                crate::ui::drawer::navigator::standalone_context_menu_layout(wm, screen).map(|m| m.rect)
            }
            // The dialog captures the whole screen while it is open.
            Self::RenameDialog => wm.rename_dialog_open().then_some(screen),
            Self::UrlMenu => wm
                .url_menu()
                .and_then(|m| crate::ui::url_menu_ui::url_menu_layout(m, screen))
                .map(|l| l.rect),
        }
    }

    /// `true` when a pointer event on the overlay that no handler claimed is swallowed. The quick
    /// terminal is not: it is a pane, and hit-testing routes its events into it.
    pub const fn swallows_pointer(self) -> bool {
        !matches!(self, Self::QuickTerminal)
    }

    /// The overlay a keyboard owner is drawn as; `None` only for the pane.
    pub const fn for_owner(owner: KeyboardOwner) -> Option<Overlay> {
        Some(match owner {
            KeyboardOwner::Pane => return None,
            KeyboardOwner::AgentsHud => Self::AgentsHud,
            KeyboardOwner::CommandWindow => Self::CommandWindow,
            KeyboardOwner::Clipboard => Self::Clipboard,
            KeyboardOwner::TrafficMonitor => Self::TrafficMonitor,
            KeyboardOwner::GroupView => Self::GroupView,
            KeyboardOwner::Fonts => Self::Fonts,
            KeyboardOwner::Daemon => Self::Daemon,
            KeyboardOwner::ScriptStudio => Self::ScriptStudio,
            KeyboardOwner::AgentsList => Self::AgentsList,
            KeyboardOwner::SessionMap => Self::SessionMap,
            KeyboardOwner::AgentsWindow => Self::AgentsWindow,
            KeyboardOwner::Drawer => Self::Drawer,
            KeyboardOwner::McpConsole => Self::McpConsole,
            KeyboardOwner::Tray => Self::TrayStrip,
        })
    }

    /// The overlay a workspace modal is drawn as; `None` only for no modal.
    pub const fn for_modal(modal: &Modal) -> Option<Overlay> {
        Some(match modal {
            Modal::None => return None,
            Modal::Menubar { .. } => Self::MenubarDropdown,
            Modal::Help { .. }
            | Modal::Version { .. }
            | Modal::Inspector { .. }
            | Modal::Palette { .. }
            | Modal::ExitGuard(_)
            | Modal::Find { .. }
            | Modal::TmuxManager { .. } => Self::Modal,
        })
    }
}

/// What input containment remembers between two events.
#[derive(Default)]
pub(crate) struct InputCapture {
    /// The current press was consumed, so its drag and release must not reach a pane.
    press_swallowed: bool,
    /// The last key was kept from the pane because a window holds the keyboard.
    key_refused: bool,
}

impl WindowManager {
    pub(crate) fn press_swallowed(&self) -> bool {
        self.input_capture.press_swallowed
    }

    pub(crate) fn set_press_swallowed(&mut self, swallowed: bool) {
        self.input_capture.press_swallowed = swallowed;
    }

    pub(crate) fn note_key_refused(&mut self) {
        self.input_capture.key_refused = true;
    }

    /// Whether a key was refused since the last call (RPC key injection reports it).
    pub(crate) fn take_key_refused(&mut self) -> bool {
        std::mem::take(&mut self.input_capture.key_refused)
    }
}

#[cfg(test)]
#[path = "overlays_tests.rs"]
mod tests;
