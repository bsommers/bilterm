//! Protocol v2 composed-screen messages (`docs/plans/thin-client-ui.md` section 2.3): the
//! `Event`, `ClientInfo` and `Env` payloads, their bounds, and the request type that carries
//! accepted ones to the host's control plane.
//!
//! Everything here is pure data plus validation; every length/count that arrives from the wire is
//! capped via `limits` before anything is allocated from it or forwarded.

use serde::{Deserialize, Serialize};

use super::limits::*;
use super::msg::MsgError;
use crate::input::keyenv::{HostOs, KeyEnv, Surface};

/// `Attach.session` value that selects composed mode (needs the `compose` capability, proto >= 2).
pub const SCREEN_SESSION: &str = "@screen";
/// Capability string negotiated in `Hello.caps` / `HelloOk.caps`.
pub const CAP_COMPOSE: &str = "compose";
/// Reserved id of the virtual composed-screen pane on the wire. Only ever seen by clients attached
/// to `@screen`, whose session contains no real panes, so it cannot collide with a `PaneId`.
pub const SCREEN_PANE: usize = 0;

/// Modifier bits of `Key.mods` / `Mouse.mods`.
pub const MOD_SHIFT: u8 = 1;
pub const MOD_CTRL: u8 = 2;
pub const MOD_ALT: u8 = 4;
pub const MOD_SUPER: u8 = 8;
pub const MOD_HYPER: u8 = 16;
pub const MOD_META: u8 = 32;
const MOD_MASK: u8 = 0x3f;

/// Named (non-character) key codes. A `Key.code` is either one of these or exactly one char.
const NAMED_KEYS: &[&str] = &[
    "enter", "tab", "backtab", "backspace", "esc", "left", "right", "up", "down", "home", "end", "pageup",
    "pagedown", "insert", "delete", "capslock", "scrolllock", "numlock", "printscreen", "pause", "menu", "null",
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyKind {
    #[default]
    Press,
    Repeat,
    Release,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MouseKind {
    Down,
    Up,
    Drag,
    Moved,
    ScrollUp,
    ScrollDown,
    ScrollLeft,
    ScrollRight,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MouseButton {
    Left,
    Middle,
    Right,
}

/// One input event in the stable wire form (independent of crossterm/winit versions).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "k", rename_all = "snake_case")]
pub enum ClientEvent {
    /// `code`: one char (`"a"`), a named key (`"enter"`, `"pageup"`) or `"f1"`..`"f24"`. `text` is
    /// the composed text when it differs from the key (IME, dead keys).
    Key {
        code: String,
        #[serde(default)]
        mods: u8,
        #[serde(default)]
        kind: KeyKind,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
    },
    Mouse {
        kind: MouseKind,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        button: Option<MouseButton>,
        col: u16,
        row: u16,
        #[serde(default)]
        mods: u8,
    },
    /// Bracketed-paste text. Larger pastes are split into chunks of at most
    /// `MAX_PASTE_CHUNK_BYTES`; every chunk but the last sets `more`.
    Paste {
        text: String,
        #[serde(default)]
        more: bool,
    },
    Focus {
        gained: bool,
    },
    Resize {
        cols: u16,
        rows: u16,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        px_w: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        px_h: Option<u32>,
    },
}

fn key_code_ok(code: &str) -> bool {
    if code.is_empty() || code.len() > MAX_KEY_STRING_BYTES {
        return false;
    }
    if code.chars().count() == 1 {
        return !code.chars().all(char::is_control);
    }
    if NAMED_KEYS.contains(&code) {
        return true;
    }
    code.strip_prefix('f').and_then(|n| n.parse::<u8>().ok()).is_some_and(|n| (1..=24).contains(&n))
        && !code.contains('+')
        && code.bytes().skip(1).all(|b| b.is_ascii_digit())
}

impl ClientEvent {
    /// Bounds-checks every untrusted field.
    pub fn validate(&self) -> Result<(), MsgError> {
        match self {
            Self::Key { code, mods, text, .. } => {
                if !key_code_ok(code) {
                    return Err(MsgError::Invalid("key code"));
                }
                if mods & !MOD_MASK != 0 {
                    return Err(MsgError::Invalid("key mods"));
                }
                if text.as_ref().is_some_and(|t| t.len() > MAX_KEY_STRING_BYTES) {
                    return Err(MsgError::Invalid("key text"));
                }
                Ok(())
            }
            Self::Mouse { col, row, mods, .. } => {
                if *col >= MAX_ATTACH_COLS || *row >= MAX_ATTACH_ROWS || mods & !MOD_MASK != 0 {
                    return Err(MsgError::Invalid("mouse"));
                }
                Ok(())
            }
            Self::Paste { text, .. } => {
                if text.len() > MAX_PASTE_CHUNK_BYTES { Err(MsgError::Invalid("paste")) } else { Ok(()) }
            }
            Self::Focus { .. } => Ok(()),
            Self::Resize { cols, rows, px_w, px_h } => {
                validate_dims(*cols, *rows).map_err(|_| MsgError::Invalid("resize size"))?;
                if px_w.is_some_and(|p| p > MAX_ATTACH_PIXELS) || px_h.is_some_and(|p| p > MAX_ATTACH_PIXELS) {
                    return Err(MsgError::Invalid("pixel size"));
                }
                Ok(())
            }
        }
    }

    /// Bytes charged against the shared input byte bucket (paste text only).
    pub fn payload_bytes(&self) -> usize {
        match self {
            Self::Paste { text, .. } => text.len(),
            _ => 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InfoOs {
    Macos,
    Windows,
    Linux,
    #[serde(other)]
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InfoSurface {
    Tui,
    Gui,
    #[serde(other)]
    Other,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ColorDepth {
    Mono,
    Ansi16,
    Ansi256,
    #[default]
    Truecolor,
    #[serde(other)]
    Unknown,
}

/// What the host needs to know about a client's terminal/window (sent before `Attach`, and again
/// whenever it changes).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientInfo {
    pub os: InfoOs,
    pub surface: InfoSurface,
    #[serde(default)]
    pub kitty_kb: bool,
    #[serde(default)]
    pub inside_tmux: bool,
    #[serde(default)]
    pub cell_px_w: u16,
    #[serde(default)]
    pub cell_px_h: u16,
    #[serde(default)]
    pub color_depth: ColorDepth,
    /// Graphics protocols the client can display (`"sixel"`, `"kitty"`, `"iterm2"`).
    #[serde(default)]
    pub graphics: Vec<String>,
    /// Browser ids installed on the client (`URL-01`), offered in the host's URL menu. Only ids
    /// from the client's own table are ever launched there.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub browsers: Vec<String>,
}

/// Largest accepted cell pixel size.
const MAX_CELL_PX: u16 = 1024;

impl ClientInfo {
    pub fn validate(&self) -> Result<(), MsgError> {
        if self.cell_px_w > MAX_CELL_PX || self.cell_px_h > MAX_CELL_PX {
            return Err(MsgError::Invalid("cell pixel size"));
        }
        if self.graphics.len() > MAX_INFO_GRAPHICS || self.graphics.iter().any(|g| g.len() > MAX_INFO_STRING_BYTES) {
            return Err(MsgError::Invalid("graphics"));
        }
        if self.browsers.len() > crate::url_open::MAX_BROWSERS || !self.browsers.iter().all(|b| crate::url_open::is_valid_browser_id(b)) {
            return Err(MsgError::Invalid("browsers"));
        }
        Ok(())
    }

    /// The `KeyEnv` the host should resolve this client's keystrokes with; `None` for an OS or
    /// surface this build does not know.
    pub fn key_env(&self) -> Option<KeyEnv> {
        let os = match self.os {
            InfoOs::Macos => HostOs::MacOs,
            InfoOs::Windows => HostOs::Windows,
            InfoOs::Linux => HostOs::Linux,
            InfoOs::Other => return None,
        };
        let surface = match self.surface {
            InfoSurface::Tui => Surface::Tui,
            InfoSurface::Gui => Surface::Gui,
            InfoSurface::Other => return None,
        };
        Some(KeyEnv { kitty_kb: self.kitty_kb, inside_tmux: self.inside_tmux, ..KeyEnv::new(os, surface) })
    }
}

const ENV_EXACT: &[&str] =
    &["DISPLAY", "WAYLAND_DISPLAY", "SSH_AUTH_SOCK", "TERM_PROGRAM", "TERM_PROGRAM_VERSION", "COLORTERM"];

/// `true` when `name` may be set in a client's `Env` (exact allowlist plus the `XDG_*` family).
pub fn env_name_allowed(name: &str) -> bool {
    if name.is_empty() || name.len() > MAX_ENV_NAME_BYTES {
        return false;
    }
    if !name.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_') {
        return false;
    }
    ENV_EXACT.contains(&name) || name.strip_prefix("XDG_").is_some_and(|rest| !rest.is_empty())
}

/// Validates an `Env` payload: count, allowlisted names, no duplicates, bounded NUL/control-free values.
pub fn validate_env(vars: &[(String, String)]) -> Result<(), MsgError> {
    if vars.len() > MAX_ENV_VARS {
        return Err(MsgError::Invalid("env count"));
    }
    for (i, (name, value)) in vars.iter().enumerate() {
        if !env_name_allowed(name) {
            return Err(MsgError::Invalid("env name"));
        }
        if value.len() > MAX_ENV_VALUE_BYTES || value.chars().any(char::is_control) {
            return Err(MsgError::Invalid("env value"));
        }
        if vars[..i].iter().any(|(n, _)| n == name) {
            return Err(MsgError::Invalid("env duplicate"));
        }
    }
    Ok(())
}

/// Accepted v2 input handed to the control plane (never awaited: the sink is bounded and a full
/// queue is back-pressure on the client). `Resize` events are applied through the size owner in
/// the connection and are not forwarded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ComposeRequest {
    Event { client: u64, ev: ClientEvent },
    Info { client: u64, info: ClientInfo },
    Env { client: u64, vars: Vec<(String, String)> },
    /// A chunked paste exceeded its limit: drop the chunks buffered so far for `client`, and (when
    /// `more`) the rest of that paste up to its final chunk.
    PasteAbort { client: u64, more: bool },
    /// A complete, size-checked client image upload: store it and paste its path into the focused pane.
    Image { client: u64, image: std::sync::Arc<super::sideband::UploadedImage> },
}

pub type ComposeSink = tokio::sync::mpsc::Sender<ComposeRequest>;
