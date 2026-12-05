//! Every attach-protocol cap in one place (`bounding-untrusted-resource-use`).
//!
//! Numbers come from plan sections 3.5, 11 (Q8) and 12 (T-A0 measurements: worst-case 500x200
//! row-RLE JSON grid is 2.6 MB, below the 4 MiB frame cap).

use std::time::Duration;

/// Max payload of a host -> client frame (snapshots).
pub const MAX_ATTACH_FRAME_BYTES: usize = 4 * 1024 * 1024;
/// Max payload of a client -> host frame (input/resize/ack are tiny).
pub const MAX_CLIENT_FRAME_BYTES: usize = 64 * 1024;
/// Max raw bytes in one `Input` message (before base64).
pub const MAX_INPUT_BYTES: usize = 8 * 1024;
/// Max length of the base64 text carrying `MAX_INPUT_BYTES` raw bytes (padded).
pub const MAX_INPUT_B64_LEN: usize = MAX_INPUT_BYTES.div_ceil(3) * 4;
/// Largest terminal width accepted in `Attach`/`Resize` (existing viewport clamp).
pub const MAX_ATTACH_COLS: u16 = 500;
/// Largest terminal height accepted in `Attach`/`Resize`.
pub const MAX_ATTACH_ROWS: u16 = 200;
/// Largest pixel dimension accepted in `Resize`.
pub const MAX_ATTACH_PIXELS: u32 = 32_768;
/// Max bytes of any single string field in `Hello`/`Attach`.
pub const MAX_HELLO_STRING_BYTES: usize = 256;
/// Max number of capability strings in `Hello`.
pub const MAX_HELLO_CAPS: usize = 32;
/// Max entries in `Attach.pane_filter`.
pub const MAX_PANE_FILTER: usize = 256;
/// Max bytes of an `Act` colon-command string.
pub const MAX_ACT_CMD_BYTES: usize = 4096;
/// Max bytes of a clipboard payload (matches the 1 MiB `ClipboardSet` ceiling).
pub const MAX_CLIPBOARD_BYTES: usize = 1024 * 1024;
/// Bytes a client may send before the handshake completes (pre-auth bound).
pub const HANDSHAKE_MAX_BYTES: usize = 4096;
/// Max raw text bytes in one composed-mode `Paste` event chunk. Kept at `MAX_INPUT_BYTES` so even
/// worst-case JSON escaping (6x for control characters) stays under `MAX_CLIENT_FRAME_BYTES`.
pub const MAX_PASTE_CHUNK_BYTES: usize = MAX_INPUT_BYTES;
/// Max total bytes of one chunked paste (`Paste.more = true` chain); matches the clipboard ceiling.
pub const MAX_PASTE_TOTAL_BYTES: usize = MAX_CLIPBOARD_BYTES;
/// Max bytes of a `Key.code` name and of `Key.text` (one grapheme cluster of composed input).
pub const MAX_KEY_STRING_BYTES: usize = 32;
/// Max entries in `Env.vars`.
pub const MAX_ENV_VARS: usize = 32;
/// Max bytes of an `Env` variable name.
pub const MAX_ENV_NAME_BYTES: usize = 64;
/// Max bytes of an `Env` variable value (`PATH`-like and socket paths fit).
pub const MAX_ENV_VALUE_BYTES: usize = 4096;
/// Max entries in `ClientInfo.graphics`, and bytes per entry / per other `ClientInfo` string.
pub const MAX_INFO_GRAPHICS: usize = 16;
pub const MAX_INFO_STRING_BYTES: usize = 32;
/// Most surface (sideband image) placements in one `Surfaces` frame; extras are dropped host-side.
pub const MAX_SURFACES: usize = 16;
/// Largest raw RGBA payload of one surface (a 512x512 graphic is exactly this; larger media frames are downscaled to fit).
pub const MAX_SURFACE_RGBA_BYTES: usize = 1024 * 1024;
/// Largest pixel width/height of one surface.
pub const MAX_SURFACE_PX: u16 = 2048;
/// Raw pixel bytes carried by one `Surfaces` frame (base64 adds a third; stays well under `MAX_ATTACH_FRAME_BYTES`).
pub const MAX_SURFACES_FRAME_RAW_BYTES: usize = 2 * 1024 * 1024;
/// Pixel caps for clients that negotiated `gui_pixels` (11d): the host renders pane scenes at the
/// client's own cell px, so one surface may be a whole pane. Sized for a full-screen pane on a 4K
/// display at 2x (3840x2160 backing px, 33,177,600 RGBA bytes, just under 32 MiB); everyone else
/// keeps the 1 MiB / 2048 px caps above.
pub const MAX_GUI_SURFACE_RGBA_BYTES: usize = 32 * 1024 * 1024;
/// Largest pixel width/height of one `gui_pixels` surface (covers 3840 and 2160).
pub const MAX_GUI_SURFACE_PX: u16 = 4096;
/// Raw pixel bytes carried by one `Surfaces` frame to a `gui_pixels` client: one full-size surface;
/// further new pixels wait for later frames (the usual retry).
pub const MAX_GUI_SURFACES_FRAME_RAW_BYTES: usize = MAX_GUI_SURFACE_RGBA_BYTES;
/// Pixel bytes one `gui_pixels` placement list may reference in total (carried or already held):
/// what the client keeps decoded. Two full screens (pane scenes do not overlap; top-layer and
/// shared images ride on top), instead of 16 x 32 MiB.
pub const MAX_GUI_SURFACES_HELD_BYTES: usize = 2 * MAX_GUI_SURFACE_RGBA_BYTES;
/// Host -> client frame cap on a `gui_pixels` connection: base64 of a full frame (4/3 of 32 MiB is
/// 42.7 MiB) plus the JSON around 16 items.
pub const MAX_GUI_ATTACH_FRAME_BYTES: usize = 48 * 1024 * 1024;
/// Outbound queue bound on a `gui_pixels` connection: one full surfaces frame plus the usual window.
pub const GUI_OUT_QUEUE_BYTES: usize = MAX_GUI_ATTACH_FRAME_BYTES + OUT_QUEUE_BYTES;
/// Sustained surface pixel bytes per second to a `gui_pixels` client, and the burst (one full
/// surface, so it can ever be carried).
pub const GUI_SURFACE_BYTES_PER_SEC: usize = 64 * 1024 * 1024;
pub const GUI_SURFACE_BURST_BYTES: usize = MAX_GUI_SURFACE_RGBA_BYTES;

/// The pixel-surface caps one connection uses, on both ends: [`SurfaceLimits::BASE`] for every
/// client, [`SurfaceLimits::GUI`] once `gui_pixels` is negotiated.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SurfaceLimits {
    /// Raw RGBA bytes of one surface.
    pub surface_bytes: usize,
    /// Pixel width/height of one surface.
    pub surface_px: u16,
    /// Raw pixel bytes carried by one `Surfaces` frame.
    pub frame_raw_bytes: usize,
    /// Pixel bytes referenced by one placement list (carried or held).
    pub held_bytes: usize,
    /// Host -> client frame payload cap.
    pub frame_bytes: usize,
    /// Outbound queue bound.
    pub out_queue_bytes: usize,
    /// Pixel byte rate and burst.
    pub bytes_per_sec: usize,
    pub burst_bytes: usize,
}

impl SurfaceLimits {
    pub const BASE: Self = Self {
        surface_bytes: MAX_SURFACE_RGBA_BYTES,
        surface_px: MAX_SURFACE_PX,
        frame_raw_bytes: MAX_SURFACES_FRAME_RAW_BYTES,
        held_bytes: MAX_SURFACES * MAX_SURFACE_RGBA_BYTES,
        frame_bytes: MAX_ATTACH_FRAME_BYTES,
        out_queue_bytes: OUT_QUEUE_BYTES,
        bytes_per_sec: SURFACE_BYTES_PER_SEC,
        burst_bytes: SURFACE_BURST_BYTES,
    };
    pub const GUI: Self = Self {
        surface_bytes: MAX_GUI_SURFACE_RGBA_BYTES,
        surface_px: MAX_GUI_SURFACE_PX,
        frame_raw_bytes: MAX_GUI_SURFACES_FRAME_RAW_BYTES,
        held_bytes: MAX_GUI_SURFACES_HELD_BYTES,
        frame_bytes: MAX_GUI_ATTACH_FRAME_BYTES,
        out_queue_bytes: GUI_OUT_QUEUE_BYTES,
        bytes_per_sec: GUI_SURFACE_BYTES_PER_SEC,
        burst_bytes: GUI_SURFACE_BURST_BYTES,
    };

    /// The limits for a connection that did (`true`) or did not negotiate `gui_pixels`.
    pub const fn for_gui_pixels(gui_pixels: bool) -> Self {
        if gui_pixels { Self::GUI } else { Self::BASE }
    }
}

/// Most overlay rects and smooth-scroll hints in one `GuiLayer` (11d). Past the overlay cap the
/// host sends one whole-screen rect instead (hides all pane pixels, the PR 9 rule).
pub const MAX_GUI_OVERLAYS: usize = 32;
pub const MAX_GUI_SCROLL_HINTS: usize = 64;
/// Most distinct client cell sizes the host renders GUI pixel scenes for per tick (11d); clients
/// past it get the shared surfaces only.
pub const MAX_GUI_PX_VARIANTS: usize = 4;
/// Max bytes of the family name in a `FontNotice`.
pub const MAX_FONT_FAMILY_BYTES: usize = 128;
/// Shortest interval between pixel re-sends of one surface whose geometry is unchanged (media canvases).
pub const SURFACE_MIN_INTERVAL: Duration = Duration::from_millis(100);
/// Sustained surface pixel bytes per second per client, and the burst on top.
pub const SURFACE_BYTES_PER_SEC: usize = 8 * 1024 * 1024;
pub const SURFACE_BURST_BYTES: usize = 4 * 1024 * 1024;
/// Raw image bytes in one `ImageChunk` (base64 text stays well under `MAX_CLIENT_FRAME_BYTES`).
pub const MAX_IMAGE_CHUNK_BYTES: usize = 32 * 1024;
/// Length of the base64 text carrying `MAX_IMAGE_CHUNK_BYTES` raw bytes (padded).
pub const MAX_IMAGE_CHUNK_B64_LEN: usize = MAX_IMAGE_CHUNK_BYTES.div_ceil(3) * 4;
/// Wire ceiling for a declared upload size (matches the config ceiling of `[clipboard.images] max_image_mib`); the live limit is the configured one.
pub const MAX_IMAGE_UPLOAD_CEILING: u64 = 64 * 1024 * 1024;
/// A half-received upload is dropped when its next chunk does not arrive within this time.
pub const IMAGE_UPLOAD_STALE: Duration = Duration::from_secs(30);
/// Sustained upload bytes per second per client and the burst on top.
pub const IMAGE_UPLOAD_BYTES_PER_SEC: usize = 4 * 1024 * 1024;
pub const IMAGE_UPLOAD_BURST_BYTES: usize = 1024 * 1024;
/// Time allowed for the handshake to complete.
pub const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);

// Host-side limits consumed by later tasks; declared here so there is one source of truth.
pub const MAX_ATTACH_CLIENTS: usize = 16;
pub const MAX_UNACKED_FRAMES: usize = 4;
pub const OUT_QUEUE_FRAMES: usize = 8;
pub const OUT_QUEUE_BYTES: usize = 16 * 1024 * 1024;
pub const IN_QUEUE_FRAMES: usize = 32;
/// Composed-mode requests queued for the control plane. Larger than `IN_QUEUE_FRAMES`: a fast typist or a key-repeat burst delivers dozens of events inside one 25 ms host tick and each is a separate message that must not be dropped.
pub const COMPOSE_QUEUE_FRAMES: usize = 2048;
pub const LAG_DEADLINE: Duration = Duration::from_secs(5);
pub const KICK_DEADLINE: Duration = Duration::from_secs(30);
pub const PING_INTERVAL: Duration = Duration::from_secs(15);
pub const MAX_MISSED_PINGS: u32 = 3;
pub const INPUT_RATE_BYTES_PER_SEC: usize = 1024 * 1024;
pub const INPUT_BURST_BYTES: usize = 256 * 1024;
pub const MAX_ACT_PER_SEC: u32 = 100;
/// Sustained composed-mode `Event`s per second (key/mouse/focus/resize; paste text is metered
/// against the input byte bucket as well) and the burst allowed on top.
pub const MAX_EVENTS_PER_SEC: u32 = 1000;
pub const EVENT_BURST: u32 = 2000;
/// Sustained `ClientInfo` + `Env` messages per second (one shared bucket) and burst.
pub const MAX_CONTROL_PER_SEC: u32 = 4;
pub const CONTROL_BURST: u32 = 8;

/// Why a size was rejected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LimitError {
    ZeroDimension,
    TooWide(u16),
    TooTall(u16),
}

impl std::fmt::Display for LimitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ZeroDimension => write!(f, "terminal size must be at least 1x1"),
            Self::TooWide(c) => write!(f, "cols {c} exceeds {MAX_ATTACH_COLS}"),
            Self::TooTall(r) => write!(f, "rows {r} exceeds {MAX_ATTACH_ROWS}"),
        }
    }
}

impl std::error::Error for LimitError {}

/// Validates a client-declared terminal size before anything is sized from it.
pub fn validate_dims(cols: u16, rows: u16) -> Result<(), LimitError> {
    if cols == 0 || rows == 0 {
        return Err(LimitError::ZeroDimension);
    }
    if cols > MAX_ATTACH_COLS {
        return Err(LimitError::TooWide(cols));
    }
    if rows > MAX_ATTACH_ROWS {
        return Err(LimitError::TooTall(rows));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dims_boundaries() {
        assert!(validate_dims(1, 1).is_ok());
        assert!(validate_dims(MAX_ATTACH_COLS, MAX_ATTACH_ROWS).is_ok());
        assert_eq!(validate_dims(0, 5), Err(LimitError::ZeroDimension));
        assert_eq!(validate_dims(5, 0), Err(LimitError::ZeroDimension));
        assert_eq!(validate_dims(MAX_ATTACH_COLS + 1, 5), Err(LimitError::TooWide(MAX_ATTACH_COLS + 1)));
        assert_eq!(validate_dims(5, MAX_ATTACH_ROWS + 1), Err(LimitError::TooTall(MAX_ATTACH_ROWS + 1)));
        assert!(validate_dims(u16::MAX, u16::MAX).is_err());
    }

    #[test]
    fn frame_caps_match_plan() {
        assert_eq!(MAX_ATTACH_FRAME_BYTES, 4 << 20);
        assert_eq!(MAX_CLIENT_FRAME_BYTES, 64 << 10);
        assert_eq!(MAX_INPUT_B64_LEN, 10_924);
        // A 500x200 worst-case measured snapshot (2.6 MB) fits.
        let measured_worst = std::hint::black_box(2_600_000usize);
        assert!(measured_worst < MAX_ATTACH_FRAME_BYTES);
    }

    #[test]
    fn gui_surface_caps_cover_a_4k_2x_screen_and_fit_their_frame() {
        let full_4k = 3840 * 2160 * 4;
        let g = SurfaceLimits::GUI;
        assert!(full_4k <= g.surface_bytes && g.surface_bytes - full_4k < 1 << 20, "tight above a 4K full screen");
        assert!(3840 <= g.surface_px, "the long side of a 4K screen");
        // An 80x24 pane at 9x18 px (720x432) needed downscaling under the base cap, not under GUI.
        assert!(720 * 432 * 4 > SurfaceLimits::BASE.surface_bytes && 720 * 432 * 4 <= g.surface_bytes);
        assert!(g.burst_bytes >= g.surface_bytes && g.frame_raw_bytes >= g.surface_bytes, "a full surface can be carried");
        // base64 of a full frame plus JSON for MAX_SURFACES items fits the GUI frame cap.
        assert!(g.frame_raw_bytes.div_ceil(3) * 4 + MAX_SURFACES * 512 < g.frame_bytes);
        assert!(g.out_queue_bytes >= g.frame_bytes + OUT_QUEUE_BYTES);
        assert!(g.held_bytes >= g.surface_bytes && g.held_bytes <= 64 << 20, "held pixels stay bounded");
        let b = SurfaceLimits::BASE;
        assert_eq!((b.surface_bytes, b.surface_px, b.frame_bytes), (1 << 20, 2048, 4 << 20), "non-GUI caps unchanged");
        assert_eq!(SurfaceLimits::for_gui_pixels(false), b);
        assert_eq!(SurfaceLimits::for_gui_pixels(true), g);
    }
}
