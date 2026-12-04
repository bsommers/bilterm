//! The thin client's event loop: terminal events out as v2 `Event`s, composed frames in, with
//! reconnect when the host goes away. The host owns everything; this process can die at any time.

use std::io::{self, Write};
use std::time::{Duration, Instant};

use crossterm::event::{Event, EventStream, KeyCode, KeyModifiers};
use futures::StreamExt;
use ratatui::backend::CrosstermBackend;
use ratatui::Terminal;
use tokio::signal::unix::{signal, Signal, SignalKind};

use super::blit::{blit, osc52_sequence, title_sequence};
use super::connect::{Connector, ThinLink};
use super::imgup::{self, Capture, Uploader};
use super::screen::{Applied, Screen};
use super::surfaces::SurfaceView;
use super::translate::{translate, Dropped, EventQueue};
use crate::attach::client::link::{ComposeOpts, LinkError};
use crate::attach::client::{EXIT_DETACHED, EXIT_IO, EXIT_KICKED, EXIT_PROTOCOL, EXIT_REFUSED};
use crate::attach::compose::SCREEN_PANE;
use crate::attach::limits::{MAX_ATTACH_COLS, MAX_ATTACH_ROWS};
use crate::attach::msg::{ByeReason, ClientMsg, ErrorCode, HostMsg};
use crate::attach::compose::ClientEvent;
use crate::attach::sideband::CAP_IMAGE_UPLOAD;
use crate::clipboard_image::ImageLimits;

const TICK: Duration = Duration::from_millis(25);
/// A host `OpenUrl` is honoured only this soon after a local click or key press (`URL-01`).
const OPEN_URL_GESTURE_WINDOW: Duration = Duration::from_secs(10);
const PING_EVERY: Duration = Duration::from_secs(10);
const NOTICE_TTL: Duration = Duration::from_secs(4);
/// Skew and host-restart notices carry options the user must be able to read.
const LONG_NOTICE_TTL: Duration = Duration::from_secs(25);
/// Shown after the host came back as a different process following a crash.
pub const HOST_RESTARTED_NOTICE: &str = "host restarted - shells are fresh, scrollback restored";
/// How long to keep looking for a host that went away on its own (crash, supervisor restart).
const RECONNECT_WINDOW: Duration = Duration::from_secs(60);
/// How long after a deliberate `Bye{host_shutdown}` to wait for a successor (live restart).
const SHUTDOWN_GRACE: Duration = Duration::from_secs(5);
/// How long to wait for the new host after a live upgrade this client asked for.
const UPGRADE_WINDOW: Duration = Duration::from_secs(60);
const RECONNECT_BASE: Duration = Duration::from_millis(100);
const RECONNECT_MAX: Duration = Duration::from_secs(1);
/// How long a broken link may take to hand over what the host already sent (its `Bye`).
const BYE_DRAIN: Duration = Duration::from_millis(500);

type Term = Terminal<CrosstermBackend<io::Stdout>>;

/// How the session ended: process exit code plus an optional line for stderr.
#[derive(Debug, PartialEq, Eq)]
pub struct Outcome {
    pub code: i32,
    pub message: String,
}

fn out(code: i32, message: impl Into<String>) -> Outcome {
    Outcome { code, message: message.into() }
}

/// Where to reconnect to and how to introduce ourselves.
pub struct Target {
    /// Local host, named socket or remote relay; reconnects go through it too.
    pub connector: Connector,
    pub opts: ComposeOpts,
    /// Size caps for a clipboard image this client uploads (`[clipboard.images]`, default 10 MiB).
    pub image_limits: ImageLimits,
    /// `--upgrade-host`: upgrade an older local host live without asking.
    pub auto_upgrade: bool,
}

/// Sideband state that outlives one link: painted pixel surfaces and the image-upload counter.
struct Side {
    view: SurfaceView,
    limits: ImageLimits,
    next_upload: u64,
    up: Up,
}

/// Live host upgrade state (`super::upgrade`), across reconnects.
#[derive(Default)]
struct Up {
    /// Runtime dir and name of the local host; `None` for `--socket` / `--remote` (never offered).
    host: Option<(std::path::PathBuf, String)>,
    /// Accept without asking (`--upgrade-host`).
    auto: bool,
    /// The prompt is on screen (and where it is).
    asking: Option<super::upgrade::Prompt>,
    /// The `y` held back while waiting for `Enter`; forwarded when the prompt is declined.
    held: Option<Event>,
    /// The user said no (or let the prompt time out): not asked again by this client.
    declined: bool,
    /// The hand-over in flight.
    task: Option<super::upgrade::Pending>,
}

impl Up {
    /// The notice for a freshly attached host of `host_version`: the prompt (or the start of an
    /// unattended upgrade), the plain skew notice, or the result of an upgrade we asked for.
    fn on_attach(&mut self, host_version: &str) -> Option<String> {
        let me = crate::version_info::VERSION;
        let Some((dir, name)) = self.host.clone() else { return skew_notice(host_version) };
        if self.task.is_some() && !super::upgrade::upgradeable(me, host_version) {
            return Some(super::upgrade::reattached_notice(&name));
        }
        if self.task.is_some() || self.declined || !super::upgrade::upgradeable(me, host_version) {
            return skew_notice(host_version);
        }
        if self.auto {
            self.auto = false;
            self.task = Some(super::upgrade::start(dir, name.clone()));
            return Some(super::upgrade::started_notice(&name));
        }
        self.asking = Some(super::upgrade::Prompt::Asking);
        Some(super::upgrade::prompt_notice(me, host_version, &name))
    }
}

/// A `Ctrl+V` whose clipboard is being probed off-thread: its key events are held back (and the
/// events typed meanwhile, in order) until we know whether it was an image.
struct Probe {
    rx: tokio::sync::oneshot::Receiver<Capture>,
    key: Vec<ClientEvent>,
    held: Vec<ClientEvent>,
}

async fn probe_done(p: &mut Option<Probe>) -> Capture {
    match p.as_mut() {
        Some(pr) => (&mut pr.rx).await.unwrap_or(Capture::NoImage),
        None => std::future::pending().await,
    }
}

enum Drive {
    Exit(Outcome),
    /// The link broke (`deliberate`: the host said `Bye{host_shutdown}` first).
    Lost { why: String, deliberate: bool },
}

struct Signals {
    hup: Signal,
    term: Signal,
}

impl Signals {
    fn new() -> io::Result<Self> {
        Ok(Self { hup: signal(SignalKind::hangup())?, term: signal(SignalKind::terminate())? })
    }
}

fn terminal_size() -> (u16, u16) {
    let (c, r) = crossterm::terminal::size().unwrap_or((80, 24));
    (c.clamp(1, MAX_ATTACH_COLS), r.clamp(1, MAX_ATTACH_ROWS))
}

fn pixel_size() -> (Option<u32>, Option<u32>) {
    match crossterm::terminal::window_size() {
        Ok(w) if w.width > 0 && w.height > 0 => (Some(u32::from(w.width)), Some(u32::from(w.height))),
        _ => (None, None),
    }
}

/// A button press/release or a key press: the only events that may lead the host to open a URL.
fn is_user_gesture(ev: &Event) -> bool {
    use crossterm::event::{KeyEventKind, MouseEventKind};
    match ev {
        Event::Mouse(m) => matches!(m.kind, MouseEventKind::Down(_) | MouseEventKind::Up(_)),
        Event::Key(k) => k.kind == KeyEventKind::Press,
        _ => false,
    }
}

fn write_terminal(bytes: &[u8]) {
    let mut o = io::stdout();
    let _ = o.write_all(bytes).and_then(|()| o.flush());
}

/// Runs the session until it ends; the terminal must already be in raw/alt-screen mode.
pub async fn run(target: &Target, link: ThinLink) -> Outcome {
    let up = Up { host: target.connector.local_host().map(|(d, n)| (d.to_path_buf(), n.to_string())), auto: target.auto_upgrade, ..Up::default() };
    let mut side = Side { view: SurfaceView::new(super::term::pixel_surfaces_enabled(), crate::tmux::TmuxEnv::detect().is_some()), limits: target.image_limits, next_upload: 0, up };
    let outcome = run_with(target, link, &mut side).await;
    let _ = side.view.clear_all(&mut io::stdout());
    outcome
}

async fn run_with(target: &Target, link: ThinLink, side: &mut Side) -> Outcome {
    let mut signals = match Signals::new() {
        Ok(s) => s,
        Err(e) => return out(EXIT_IO, format!("cannot install signal handlers: {e}")),
    };
    let mut term: Term = match Terminal::new(CrosstermBackend::new(io::stdout())) {
        Ok(t) => t,
        Err(e) => return out(EXIT_IO, format!("cannot start terminal: {e}")),
    };
    let mut events = EventStream::new();
    let mut screen = Screen::default();
    let mut link = link;
    let first = side.up.on_attach(&link.info.host_version);
    let mut pending: Option<String> = join_notices(target.connector.attached_notice(), first);
    loop {
        match drive(&mut term, &mut events, &mut signals, &mut screen, &mut link, side, pending.take()).await {
            Drive::Exit(o) => return o,
            Drive::Lost { why, deliberate } => {
                // A remote relay's own words (`ssh: ...`) say more than "host closed the connection".
                let why = target.connector.explain(&why).await;
                let old_pid = link.info.host_pid;
                let _ = side.view.render(&mut io::stdout(), false, terminal_size()); // pixels would sit over the notice
                let window = if side.up.task.is_some() { UPGRADE_WINDOW } else if deliberate { SHUTDOWN_GRACE } else { RECONNECT_WINDOW };
                side.up.asking = None;
                side.up.held = None;
                match reconnect(&mut term, &mut events, &mut signals, &mut screen, target, &why, deliberate, window).await {
                    Ok(l) => {
                        let restarted = restart_notice(deliberate, old_pid, l.info.host_pid);
                        if restarted.is_some() {
                            write_terminal(b"\x07"); // a crashed host that came back is worth a bell
                        }
                        pending = join_notices(restarted, side.up.on_attach(&l.info.host_version));
                        link = l;
                    }
                    Err(o) => return o,
                }
            }
        }
    }
}

fn join_notices(a: Option<String>, b: Option<String>) -> Option<String> {
    match (a, b) {
        (Some(a), Some(b)) => Some(format!("{a} | {b}")),
        (a, b) => a.or(b),
    }
}

/// The skew notice for a host of version `host_version`, relative to this build.
fn skew_notice(host_version: &str) -> Option<String> {
    super::skew::skew_notice(crate::version_info::VERSION, host_version)
}

/// The notice to show on reconnect: a different host process after the link broke without a
/// deliberate shutdown means the host crashed and the supervisor restarted it (a live hand-off
/// says `Bye{host_shutdown}` first and keeps the shells).
fn restart_notice(deliberate: bool, old_pid: u32, new_pid: u32) -> Option<String> {
    (!deliberate && old_pid != new_pid).then(|| HOST_RESTARTED_NOTICE.to_string())
}

/// A host `Bye` as either the end of the session or a reason to look for the host again.
fn bye(reason: ByeReason) -> Result<Outcome, (String, bool)> {
    match reason {
        ByeReason::ClientQuit => Ok(out(EXIT_DETACHED, "")),
        ByeReason::Kicked => Ok(out(EXIT_KICKED, "kicked by the host")),
        ByeReason::HostShutdown => Err(("host shut down".into(), true)),
        ByeReason::LaggedResyncFailed => Err(("fell too far behind the host".into(), false)),
        ByeReason::IdleTimeout => Err(("idle timeout".into(), false)),
        ByeReason::Unknown => Err(("disconnected by the host".into(), false)),
    }
}

async fn drive(term: &mut Term, events: &mut EventStream, signals: &mut Signals, screen: &mut Screen, link: &mut ThinLink, side: &mut Side, first_notice: Option<String>) -> Drive {
    let mut queue = EventQueue::new();
    let mut tick = tokio::time::interval(TICK);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut notice: Option<(String, Instant, Duration)> = first_notice.map(|m| (m, Instant::now(), LONG_NOTICE_TTL));
    let mut last_ping = Instant::now();
    let mut ping_n = 0u64;
    let mut dirty = true;
    let can_upload = link.info.caps.iter().any(|c| c == CAP_IMAGE_UPLOAD);
    let mut probe: Option<Probe> = None;
    let mut upload: Option<Uploader> = None;
    let mut bad_pixels_noted = false;
    // URL-01: the host may only open a URL here right after the user clicked or typed.
    let mut last_gesture: Option<Instant> = None;
    // A reconnect starts from a fresh keyboard: nothing typed during the outage is replayed.
    macro_rules! say {
        ($($a:tt)*) => {{ notice = Some((format!($($a)*), Instant::now(), NOTICE_TTL)); dirty = true; }};
    }
    loop {
        if dirty {
            dirty = false;
            let text = notice.as_ref().map(|(m, _, _)| m.as_str());
            if let Err(e) = term.draw(|f| blit(f, screen, text)) {
                return Drive::Exit(out(EXIT_IO, format!("terminal error: {e}")));
            }
        }
        // Pixels (kitty graphics) go over the cells just drawn; cheap when nothing changed. A
        // terminal write failure here is not worth ending the session for.
        let _ = side.view.render(&mut io::stdout(), notice.is_none(), terminal_size());
        let lost: String = tokio::select! {
            _ = signals.hup.recv() => return Drive::Exit(out(EXIT_DETACHED, "")),
            _ = signals.term.recv() => return Drive::Exit(out(EXIT_DETACHED, "")),
            ev = events.next() => {
                match ev {
                    Some(Ok(ev)) => {
                        if let Some(state) = side.up.asking {
                            use super::upgrade::Step;
                            let name = side.up.host.as_ref().map_or("main", |(_, n)| n.as_str()).to_string();
                            match super::upgrade::step(state, &ev) {
                                Step::Arm => {
                                    side.up.asking = Some(super::upgrade::Prompt::Armed);
                                    side.up.held = Some(ev);
                                    notice = Some((super::upgrade::armed_notice(&name), Instant::now(), LONG_NOTICE_TTL));
                                    dirty = true;
                                    continue;
                                }
                                Step::Accept => {
                                    side.up.asking = None;
                                    side.up.held = None;
                                    if let Some((dir, _)) = side.up.host.clone() {
                                        side.up.task = Some(super::upgrade::start(dir, name.clone()));
                                        notice = Some((super::upgrade::started_notice(&name), Instant::now(), LONG_NOTICE_TTL));
                                        dirty = true;
                                    }
                                    continue;
                                }
                                Step::Decline { forward } => {
                                    side.up.asking = None;
                                    side.up.declined = true;
                                    say!("{}", super::upgrade::declined_notice(&name));
                                    // The held `y` and this key were meant for the shell.
                                    let held = side.up.held.take();
                                    if !forward {
                                        continue;
                                    }
                                    if let Some(Ok(list)) = held.map(|h| translate(&h, pixel_size())) {
                                        list.into_iter().for_each(|e| { queue.push(e); });
                                    }
                                }
                                Step::Wait => continue,
                                Step::PassThrough => {}
                            }
                        }
                        if is_user_gesture(&ev) {
                            last_gesture = Some(Instant::now());
                        }
                        if matches!(ev, Event::Resize(..)) {
                            let _ = term.autoresize();
                            let _ = side.view.invalidate(&mut io::stdout()); // a resize clears the terminal's images
                            dirty = true;
                        }
                        match translate(&ev, pixel_size()) {
                            Ok(list) => {
                                if can_upload && probe.is_none() && upload.is_none() && imgup::is_plain_ctrl_v(&ev) {
                                    // Ask the local clipboard for an image before the host sees this Ctrl+V.
                                    let (tx, rx) = tokio::sync::oneshot::channel();
                                    let limits = side.limits;
                                    tokio::task::spawn_blocking(move || { let _ = tx.send(imgup::capture(&limits)); });
                                    probe = Some(Probe { rx, key: list, held: Vec::new() });
                                } else if let Some(p) = probe.as_mut() {
                                    p.held.extend(list);
                                } else {
                                    list.into_iter().for_each(|e| { queue.push(e); });
                                }
                            }
                            Err(Dropped::PasteTooLarge) => say!("paste too large: dropped"),
                            Err(Dropped::Unmappable) => {}
                        }
                        if let Err(e) = flush(link, &mut queue).await { e.to_string() } else { continue }
                    }
                    // The terminal is gone (closed window, hangup): nothing to draw on, nothing to keep.
                    Some(Err(_)) | None => return Drive::Exit(out(EXIT_DETACHED, "")),
                }
            }
            res = super::upgrade::done(&mut side.up.task) => {
                side.up.task = None;
                let name = side.up.host.as_ref().map_or("main", |(_, n)| n.as_str()).to_string();
                let text = match res {
                    Ok(r) => super::upgrade::done_notice(&r),
                    Err(e) => {
                        write_terminal(b"\x07");
                        super::upgrade::failed_notice(&name, &e)
                    }
                };
                notice = Some((text, Instant::now(), LONG_NOTICE_TTL));
                dirty = true;
                continue
            }
            cap = probe_done(&mut probe) => {
                if let Some(p) = probe.take() {
                    match cap {
                        Capture::Image(bytes) => {
                            side.next_upload += 1;
                            match Uploader::new(side.next_upload, bytes) {
                                Some(u) => { upload = Some(u); say!("sending clipboard image to the host..."); }
                                None => say!("clipboard image is empty or too large"),
                            }
                        }
                        Capture::NoImage => p.key.into_iter().for_each(|e| { queue.push(e); }),
                        Capture::Refused(why) => say!("{why}"),
                    }
                    p.held.into_iter().for_each(|e| { queue.push(e); });
                }
                if let Err(e) = flush(link, &mut queue).await { e.to_string() } else { continue }
            }
            msg = link.recv() => match msg {
                Ok(m) => match screen.apply(m) {
                    Ok(Applied::Nothing) => continue,
                    Ok(Applied::Frame { seq }) => {
                        dirty = true;
                        if let Some(t) = screen.take_title() {
                            write_terminal(title_sequence(&t).as_bytes());
                        }
                        match link.send(&ClientMsg::Ack { pane: SCREEN_PANE, seq }).await { Ok(()) => continue, Err(e) => e.to_string() }
                    }
                    Ok(Applied::Bell) => { write_terminal(b"\x07"); continue }
                    Ok(Applied::Surfaces { screen_cols, screen_rows, items }) => {
                        if side.view.apply(screen_cols, screen_rows, &items).is_err() && !bad_pixels_noted {
                            bad_pixels_noted = true;
                            say!("ignored a malformed pixel frame from the host");
                        }
                        continue
                    }
                    Ok(Applied::OpenUrl { url, browser }) => {
                        if last_gesture.is_none_or(|t| t.elapsed() > OPEN_URL_GESTURE_WINDOW) {
                            say!("ignored a URL open the host sent without a recent click");
                            continue
                        }
                        last_gesture = None;
                        match crate::url_open::open_url(&url, browser.as_deref()) {
                            Ok(m) => say!("{m}"),
                            Err(e) => say!("could not open URL: {e}"),
                        }
                        continue
                    }
                    Ok(Applied::Clipboard { kind, data_b64 }) => {
                        let tmux = crate::tmux::TmuxEnv::detect().is_some();
                        if let Some(seq) = osc52_sequence(&kind, &data_b64, tmux) {
                            write_terminal(seq.as_bytes());
                        }
                        continue
                    }
                    Ok(Applied::Bye(r)) => match bye(r) {
                        Ok(o) => return Drive::Exit(o),
                        Err((why, deliberate)) => return Drive::Lost { why, deliberate },
                    },
                    Ok(Applied::HostError(code, text)) => {
                        if upload.take().is_some() {
                            // The host refused the image (size, budget, role): stop sending the rest.
                            say!("image paste refused by the host: {text}");
                            continue
                        }
                        match code {
                            ErrorCode::RateLimited => { queue.on_refused(Instant::now()); say!("host rate-limited input; backing off"); }
                            ErrorCode::ReadOnly => say!("host says this client is read-only"),
                            _ => say!("host: {text}"),
                        }
                        continue
                    }
                    Err(e) => return Drive::Exit(out(EXIT_PROTOCOL, format!("protocol error: {e}"))),
                },
                Err(LinkError::Frame(_) | LinkError::Msg(_)) => return Drive::Exit(out(EXIT_PROTOCOL, "malformed data from the host")),
                Err(e) => e.to_string(),
            },
            _ = tick.tick() => {
                let now = Instant::now();
                if notice.as_ref().is_some_and(|(_, t, ttl)| now.duration_since(*t) > *ttl) {
                    notice = None;
                    dirty = true;
                    if side.up.asking.take().is_some() {
                        // An unanswered prompt is a no: nothing happens to the host.
                        side.up.declined = true;
                        if let Some(Ok(list)) = side.up.held.take().map(|h| translate(&h, pixel_size())) {
                            list.into_iter().for_each(|e| { queue.push(e); });
                        }
                    }
                }
                if let Some(m) = upload.as_mut().and_then(Uploader::next_msg) {
                    let last = matches!(m, ClientMsg::ImageChunk { last: true, .. });
                    if let Err(e) = link.send(&m).await {
                        return self::lost(link, e.to_string()).await;
                    }
                    if last {
                        upload = None;
                        say!("clipboard image sent to the host");
                    }
                }
                let sent = flush(link, &mut queue).await;
                match sent {
                    Err(e) => e.to_string(),
                    Ok(()) if now.duration_since(last_ping) >= PING_EVERY => {
                        last_ping = now;
                        ping_n += 1;
                        match link.send(&ClientMsg::Ping { n: ping_n }).await { Ok(()) => continue, Err(e) => e.to_string() }
                    }
                    Ok(()) => continue,
                }
            }
        };
        return self::lost(link, lost).await;
    }
}

/// The link broke with `why`. A host that ends (`:quit --end`) writes `Bye{host_shutdown}` and
/// closes; if we were sending at that moment (an `Ack`, a key) the write fails with `EPIPE`
/// before the `Bye` was read, so read what the host already sent before deciding the loss was
/// unannounced. Bounded: a host that is alive but stuck cannot hold the client here.
async fn lost(link: &mut ThinLink, why: String) -> Drive {
    let said_bye = async {
        loop {
            match link.recv().await {
                Ok(HostMsg::Bye { reason }) => return Some(reason),
                Ok(_) => {}
                Err(_) => return None,
            }
        }
    };
    match tokio::time::timeout(BYE_DRAIN, said_bye).await {
        Ok(Some(reason)) => match bye(reason) {
            Ok(o) => Drive::Exit(o),
            Err((why, deliberate)) => Drive::Lost { why, deliberate },
        },
        _ => Drive::Lost { why, deliberate: false },
    }
}

/// Sends every queued event the pacer allows.
async fn flush(link: &mut ThinLink, queue: &mut EventQueue) -> Result<(), LinkError> {
    let now = Instant::now();
    while let Some(ev) = queue.next(now) {
        link.send(&ClientMsg::Event { ev }).await?;
        queue.on_sent();
    }
    Ok(())
}

fn jitter(base: Duration, salt: u32) -> Duration {
    let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos());
    let frac = f64::from(n.wrapping_mul(2_654_435_761).wrapping_add(salt) % 1000) / 1000.0; // 0..1
    base.mul_f64(0.75 + 0.5 * frac)
}

/// Tries to reach the host again until it answers, is clearly gone, or the window closes. The
/// last frame stays on screen with a "host restarting" line; keystrokes typed meanwhile are
/// discarded (Ctrl-C gives up).
#[allow(clippy::too_many_arguments)]
async fn reconnect(term: &mut Term, events: &mut EventStream, signals: &mut Signals, screen: &mut Screen, target: &Target, why: &str, deliberate: bool, window: Duration) -> Result<ThinLink, Outcome> {
    let start = Instant::now();
    let mut attempt = 0u32;
    let mut size = terminal_size();
    let c = &target.connector;
    // The latest failure of a reconnect attempt (remote: what `ssh` said), shown with the reason.
    let mut detail: Option<String> = None;
    loop {
        let reason = detail.as_ref().map_or_else(|| why.to_string(), |d| format!("{why}; {d}"));
        let text = c.reconnect_text(&reason);
        let _ = term.draw(|f| blit(f, screen, Some(&text)));
        let gone = !c.host_may_return();
        if attempt > 0 || gone {
            match c.connect(size.0, size.1, &target.opts, false).await {
                Ok(l) => return Ok(l),
                Err(e @ (LinkError::Refused(_) | LinkError::Host(..) | LinkError::Handshake(_) | LinkError::HostTooOld { .. })) if !c.is_remote() => return Err(out(EXIT_REFUSED, e.to_string())),
                // Over ssh a handshake that times out is a slow or broken link, not a verdict.
                Err(e @ (LinkError::Refused(_) | LinkError::Host(..) | LinkError::HostTooOld { .. })) => return Err(out(EXIT_REFUSED, e.to_string())),
                Err(e) => detail = Some(c.explain(&e.to_string()).await),
            }
        }
        if gone {
            let msg = if deliberate { "host ended".to_string() } else { c.gone_message() };
            return Err(out(if deliberate { EXIT_DETACHED } else { EXIT_IO }, msg));
        }
        if start.elapsed() >= window {
            // A socket/remote host that shut down on purpose (`:quit --end`) and has no successor ended.
            if deliberate && !c.checks_host() {
                return Err(out(EXIT_DETACHED, "host ended"));
            }
            return Err(out(EXIT_IO, format!("lost connection to {} ({reason}) and it did not come back", c.label())));
        }
        attempt += 1;
        let delay = jitter((RECONNECT_BASE * 2u32.pow(attempt.min(4))).min(RECONNECT_MAX), attempt);
        let sleep = tokio::time::sleep(delay);
        tokio::pin!(sleep);
        loop {
            tokio::select! {
                _ = &mut sleep => break,
                _ = signals.hup.recv() => return Err(out(EXIT_DETACHED, "")),
                _ = signals.term.recv() => return Err(out(EXIT_DETACHED, "")),
                ev = events.next() => match ev {
                    Some(Ok(Event::Key(k))) if k.code == KeyCode::Char('c') && k.modifiers.contains(KeyModifiers::CONTROL) => return Err(out(EXIT_IO, "gave up waiting for the host")),
                    Some(Ok(Event::Resize(c, r))) => { size = (c.clamp(1, MAX_ATTACH_COLS), r.clamp(1, MAX_ATTACH_ROWS)); let _ = term.autoresize(); }
                    Some(Ok(_)) => {}
                    Some(Err(_)) | None => return Err(out(EXIT_DETACHED, "")),
                },
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bye_reasons_split_into_exit_and_reconnect() {
        assert_eq!(bye(ByeReason::ClientQuit).unwrap().code, EXIT_DETACHED);
        assert_eq!(bye(ByeReason::Kicked).unwrap().code, EXIT_KICKED);
        assert!(bye(ByeReason::HostShutdown).unwrap_err().1, "a deliberate shutdown gets the short grace window");
        for r in [ByeReason::LaggedResyncFailed, ByeReason::IdleTimeout, ByeReason::Unknown] {
            assert!(!bye(r).unwrap_err().1);
        }
    }

    /// A handshaken link whose host then says `bye` and hangs up (a fake host on a duplex pipe).
    async fn link_then_bye(bye: Option<ByeReason>) -> ThinLink {
        use crate::attach::frame::{Direction, FrameReader};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let (a, mut b) = tokio::io::duplex(8192);
        let host = tokio::spawn(async move {
            let (mut r, mut buf, mut got) = (FrameReader::new(Direction::ClientToHost), [0u8; 1024], 0);
            while got < 2 {
                let n = b.read(&mut buf).await.unwrap();
                let before = got;
                got += r.push_all(&buf[..n]).unwrap().len();
                if before == 0 && got >= 1 {
                    let ok = HostMsg::HelloOk { proto: 1, host_version: "t".into(), host_name: "h".into(), host_pid: 7, caps: vec![], sessions: vec![], client_id: 3 };
                    b.write_all(&ok.encode().unwrap()).await.unwrap();
                }
            }
            b.write_all(&HostMsg::Pong { n: 1 }.encode().unwrap()).await.unwrap();
            if let Some(reason) = bye {
                b.write_all(&HostMsg::Bye { reason }.encode().unwrap()).await.unwrap();
            }
        });
        let link = crate::attach::client::link::Link::connect(Box::new(a) as super::super::connect::BoxStream, crate::attach::msg::Role::Rw, 80, 24).await.unwrap();
        host.await.unwrap(); // the host side is closed now: our next write fails
        link
    }

    #[tokio::test]
    async fn a_failed_send_after_the_host_said_bye_is_that_bye_not_a_crash() {
        // `:quit --end` races our Ack: the write hits EPIPE while the Bye sits unread.
        let mut link = link_then_bye(Some(ByeReason::HostShutdown)).await;
        let e = link.send(&ClientMsg::Ping { n: 1 }).await.unwrap_err();
        assert!(matches!(lost(&mut link, e.to_string()).await, Drive::Lost { deliberate: true, .. }), "host shutdown gets the deliberate path");
        let mut link = link_then_bye(Some(ByeReason::Kicked)).await;
        assert!(matches!(lost(&mut link, "x".into()).await, Drive::Exit(o) if o.code == EXIT_KICKED));
    }

    #[tokio::test]
    async fn a_silent_hang_up_stays_an_unannounced_loss() {
        let mut link = link_then_bye(None).await;
        let e = link.send(&ClientMsg::Ping { n: 1 }).await.unwrap_err();
        assert!(matches!(lost(&mut link, e.to_string()).await, Drive::Lost { deliberate: false, .. }));
    }

    #[test]
    fn restart_notice_only_for_a_new_host_after_an_unannounced_loss() {
        assert_eq!(restart_notice(false, 1, 2).as_deref(), Some(HOST_RESTARTED_NOTICE));
        assert_eq!(restart_notice(false, 7, 7), None, "same process: just a dropped link");
        assert_eq!(restart_notice(true, 1, 2), None, "live hand-off keeps the shells");
    }

    #[test]
    fn jitter_stays_within_a_quarter_of_the_base() {
        for salt in 0..200 {
            let d = jitter(Duration::from_millis(1000), salt);
            assert!(d >= Duration::from_millis(750) && d <= Duration::from_millis(1250), "{d:?}");
        }
    }
}
