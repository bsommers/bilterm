//! Client-side facts about this terminal and process: `ClientInfo`, the allowlisted environment,
//! and the best-effort `oom_score_adj` raise.

use crate::attach::compose::{env_name_allowed, ClientInfo, ColorDepth, InfoOs, InfoSurface};
use crate::attach::limits::{MAX_ENV_VALUE_BYTES, MAX_ENV_VARS};
use crate::input::keyenv::HostOs;

/// `oom_score_adj` the client raises itself to (the kernel prefers the highest score, so the UI
/// dies before the host). An unprivileged process may only raise it.
pub const CLIENT_OOM_SCORE_ADJ: i32 = 500;

pub fn color_depth_from(colorterm: Option<&str>, term: Option<&str>) -> ColorDepth {
    let ct = colorterm.unwrap_or("").to_ascii_lowercase();
    if ct.contains("truecolor") || ct.contains("24bit") {
        return ColorDepth::Truecolor;
    }
    let t = term.unwrap_or("");
    if t.contains("256color") {
        ColorDepth::Ansi256
    } else if t == "dumb" || t.is_empty() {
        ColorDepth::Mono
    } else if t.contains("truecolor") || t.contains("direct") {
        ColorDepth::Truecolor
    } else {
        ColorDepth::Ansi16
    }
}

/// Cell size in pixels from the terminal's reported window size (0 when it does not say).
pub fn cell_px(columns: u16, rows: u16, width: u16, height: u16) -> (u16, u16) {
    if columns == 0 || rows == 0 {
        return (0, 0);
    }
    (width / columns, height / rows)
}

/// What the host needs to resolve this client's keystrokes and size its frames.
pub fn client_info() -> ClientInfo {
    let (cw, ch) = crossterm::terminal::window_size().map_or((0, 0), |w| cell_px(w.columns, w.rows, w.width, w.height));
    ClientInfo {
        os: match HostOs::detect() {
            HostOs::MacOs => InfoOs::Macos,
            HostOs::Windows => InfoOs::Windows,
            HostOs::Linux => InfoOs::Linux,
        },
        surface: InfoSurface::Tui,
        kitty_kb: crate::input::keyenv::kitty_active(),
        inside_tmux: crate::tmux::TmuxEnv::detect().is_some(),
        cell_px_w: cw,
        cell_px_h: ch,
        color_depth: color_depth_from(std::env::var("COLORTERM").ok().as_deref(), std::env::var("TERM").ok().as_deref()),
        graphics: if pixel_surfaces_enabled() { vec!["kitty".to_string()] } else { Vec::new() },
        browsers: crate::url_open::installed_browser_ids(),
    }
}

/// `true` when this terminal was opted in to kitty graphics (`BILTERM_BROWSER_GFX=kitty|auto`, the
/// same switch as the in-process true-pixel path; environment sniffing alone is unreliable over
/// SSH and multiplexers, so the default stays half-block cells).
pub fn pixel_surfaces_enabled() -> bool {
    matches!(crate::ui::tui_media_gfx::TuiPixelProto::detect(), crate::ui::tui_media_gfx::TuiPixelProto::Kitty)
}

/// Capabilities offered beside `compose`: client-side image paste and URL opening always, pixel `surfaces` when
/// the terminal paints kitty graphics.
pub fn sideband_caps() -> Vec<String> {
    use crate::attach::sideband::{CAP_IMAGE_UPLOAD, CAP_OPEN_URL, CAP_SURFACES};
    let mut caps = vec![CAP_IMAGE_UPLOAD.to_string(), CAP_OPEN_URL.to_string()];
    if pixel_surfaces_enabled() {
        caps.push(CAP_SURFACES.to_string());
    }
    caps
}

/// Allowlisted variables (names the host accepts, bounded values) from `vars`, at most
/// `MAX_ENV_VARS`, sorted by name so the message is deterministic.
pub fn allowlisted_env<I: IntoIterator<Item = (String, String)>>(vars: I) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = vars
        .into_iter()
        .filter(|(n, v)| env_name_allowed(n) && v.len() <= MAX_ENV_VALUE_BYTES && !v.chars().any(char::is_control))
        .collect();
    out.sort();
    out.dedup_by(|a, b| a.0 == b.0);
    out.truncate(MAX_ENV_VARS);
    out
}

/// This process's environment, allowlisted for `Env`.
pub fn current_env() -> Vec<(String, String)> {
    allowlisted_env(std::env::vars_os().filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?))))
}

/// The score to write given the current one: raise to the target, never lower.
pub fn raised_oom_score(current: i32) -> Option<i32> {
    (current < CLIENT_OOM_SCORE_ADJ).then_some(CLIENT_OOM_SCORE_ADJ)
}

/// Raises this process's `oom_score_adj` on Linux so the kernel kills the UI before the host.
/// Best effort: any failure is ignored (never fatal). No-op elsewhere.
pub fn raise_oom_score_adj() {
    #[cfg(target_os = "linux")]
    {
        let path = "/proc/self/oom_score_adj";
        let current = std::fs::read_to_string(path).ok().and_then(|s| s.trim().parse::<i32>().ok()).unwrap_or(0);
        if let Some(v) = raised_oom_score(current) {
            let _ = std::fs::write(path, v.to_string());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn color_depth_follows_colorterm_then_term() {
        assert_eq!(color_depth_from(Some("truecolor"), Some("xterm")), ColorDepth::Truecolor);
        assert_eq!(color_depth_from(Some("24bit"), None), ColorDepth::Truecolor);
        assert_eq!(color_depth_from(None, Some("xterm-256color")), ColorDepth::Ansi256);
        assert_eq!(color_depth_from(None, Some("linux")), ColorDepth::Ansi16);
        assert_eq!(color_depth_from(None, Some("dumb")), ColorDepth::Mono);
        assert_eq!(color_depth_from(None, None), ColorDepth::Mono);
    }

    #[test]
    fn cell_px_divides_and_guards_zero() {
        assert_eq!(cell_px(100, 50, 1000, 1000), (10, 20));
        assert_eq!(cell_px(0, 50, 1000, 1000), (0, 0));
    }

    #[test]
    fn env_is_allowlisted_deduped_and_bounded() {
        let vars = [
            ("DISPLAY", ":0"),
            ("SECRET_TOKEN", "x"),
            ("XDG_RUNTIME_DIR", "/run/user/1"),
            ("DISPLAY", ":1"),
            ("COLORTERM", "bad\nvalue"),
            ("SSH_AUTH_SOCK", "/run/user/1/agent"),
        ]
        .map(|(n, v)| (n.to_string(), v.to_string()));
        let out = allowlisted_env(vars);
        let names: Vec<&str> = out.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["DISPLAY", "SSH_AUTH_SOCK", "XDG_RUNTIME_DIR"]);
        assert!(crate::attach::compose::validate_env(&out).is_ok());
        let many = (0..100).map(|i| (format!("XDG_V{i:03}"), "v".to_string()));
        assert_eq!(allowlisted_env(many).len(), MAX_ENV_VARS);
    }

    #[test]
    fn oom_score_only_ever_rises() {
        assert_eq!(raised_oom_score(0), Some(CLIENT_OOM_SCORE_ADJ));
        assert_eq!(raised_oom_score(CLIENT_OOM_SCORE_ADJ), None);
        assert_eq!(raised_oom_score(900), None);
        raise_oom_score_adj(); // must never panic or fail, whatever the sandbox allows
    }
}
