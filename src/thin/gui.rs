//! GUI thin client prototype (PR 11 spike, hidden `--thin-gui`; Linux/X11 only): attaches to host
//! `main` like `bilterm --thin` but as `ClientKind::Gui`, and paints the composed cell stream plus
//! `Surfaces` in a native window through the in-process GUI's canvas. Not a product path: no
//! reconnect, no clipboard, no image paste, no URL opening. See `docs/plans/gui-thin-client-spike.md`.

use std::sync::mpsc as std_mpsc;
use std::time::Duration;

use tokio::sync::mpsc;

use crate::attach::client::link::{ComposeOpts, LinkError};
use crate::attach::compose::{ClientInfo, ColorDepth, InfoOs, InfoSurface};
use crate::attach::msg::{ClientMsg, HostMsg};
use crate::attach::sideband::CAP_SURFACES;

/// Hidden switch selecting this prototype.
pub const SWITCH: &str = "--thin-gui";

/// The window thread's ends of the link: host messages in (`None` = link lost), client messages out.
pub struct Bridge {
    pub rx: std_mpsc::Receiver<Option<HostMsg>>,
    pub tx: mpsc::UnboundedSender<ClientMsg>,
}

/// What a GUI window tells the host about itself (`surface = gui`, so keys resolve with the GUI
/// `KeyEnv`; it paints RGBA surfaces natively).
pub fn gui_client_info(cell_px: (u16, u16)) -> ClientInfo {
    ClientInfo {
        os: match crate::input::keyenv::HostOs::detect() {
            crate::input::keyenv::HostOs::MacOs => InfoOs::Macos,
            crate::input::keyenv::HostOs::Windows => InfoOs::Windows,
            crate::input::keyenv::HostOs::Linux => InfoOs::Linux,
        },
        surface: InfoSurface::Gui,
        kitty_kb: true,
        inside_tmux: false,
        cell_px_w: cell_px.0,
        cell_px_h: cell_px.1,
        color_depth: ColorDepth::Truecolor,
        graphics: vec!["kitty".to_string()],
        browsers: Vec::new(),
    }
}

/// Entry point for `bilterm --thin-gui`: returns the process exit code.
pub async fn run(args: &[String]) -> i32 {
    use crate::attach::client::{EXIT_IO, EXIT_REFUSED};
    let cfg = super::load_config(args).unwrap_or_default();
    let opts = ComposeOpts {
        client_name: "bilterm-gui-spike".into(),
        info: gui_client_info((cfg.cell_width_px.max(8), cfg.cell_height_px.max(16))),
        env: super::term::current_env(),
        extra_caps: vec![CAP_SURFACES.to_string()],
    };
    let Some((_connector, link, ())) = super::connect_local(100, 32, &opts, || Ok(())).await else { return EXIT_IO };
    let mut link = match link {
        Ok(l) => l,
        Err(e @ (LinkError::HostTooOld { .. } | LinkError::Refused(_) | LinkError::Host(..) | LinkError::Handshake(_))) => {
            eprintln!("bilterm: {e}");
            return EXIT_REFUSED;
        }
        Err(e) => {
            eprintln!("bilterm: cannot attach to the host: {e}");
            return EXIT_IO;
        }
    };
    let (in_tx, in_rx) = std_mpsc::channel::<Option<HostMsg>>();
    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<ClientMsg>();
    let pump = tokio::spawn(async move {
        let mut ping = tokio::time::interval(Duration::from_secs(10));
        let mut n = 0u64;
        loop {
            tokio::select! {
                m = link.recv() => match m {
                    Ok(m) => if in_tx.send(Some(m)).is_err() { break },
                    Err(_) => { let _ = in_tx.send(None); break }
                },
                m = out_rx.recv() => match m {
                    Some(m) => if link.send(&m).await.is_err() { let _ = in_tx.send(None); break },
                    None => { let _ = link.send(&ClientMsg::Detach {}).await; break }
                },
                _ = ping.tick() => { n += 1; let _ = link.send(&ClientMsg::Ping { n }).await; }
            }
        }
    });
    let bridge = Bridge { rx: in_rx, tx: out_tx };
    let code = tokio::task::spawn_blocking(move || window(bridge, cfg)).await.unwrap_or(EXIT_IO);
    let _ = tokio::time::timeout(Duration::from_secs(2), pump).await;
    code
}

#[cfg(not(any(windows, target_os = "macos")))]
fn window(bridge: Bridge, cfg: crate::config::BiltermConfig) -> i32 {
    match crate::ui::gui_font::linux_x11::thin_x11::run_thin_x11(bridge, cfg) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("bilterm: {e}");
            crate::attach::client::EXIT_IO
        }
    }
}

#[cfg(target_os = "macos")]
fn window(_bridge: Bridge, _cfg: crate::config::BiltermConfig) -> i32 {
    eprintln!("bilterm: --thin-gui is a Linux/X11 spike; macOS/Windows come with the port");
    crate::attach::client::EXIT_IO
}
