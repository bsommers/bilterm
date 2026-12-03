//! The thin client's event loop: terminal events out as v2 `Event`s, composed frames in, with
//! reconnect when the host goes away. The host owns everything; this process can die at any time.

use std::io::{self, Write};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use crossterm::event::{Event, EventStream, KeyCode, KeyModifiers};
use futures::StreamExt;
use ratatui::backend::CrosstermBackend;
use ratatui::Terminal;
use tokio::net::UnixStream;
use tokio::signal::unix::{signal, Signal, SignalKind};

use super::blit::{blit, osc52_sequence, title_sequence};
use super::ensure::host_may_return;
use super::screen::{Applied, Screen};
use super::translate::{translate, Dropped, EventQueue};
use crate::attach::client::link::{connect_unix_with, ComposeOpts, Link, LinkError};
use crate::attach::client::{EXIT_DETACHED, EXIT_IO, EXIT_KICKED, EXIT_PROTOCOL, EXIT_REFUSED};
use crate::attach::compose::SCREEN_PANE;
use crate::attach::limits::{MAX_ATTACH_COLS, MAX_ATTACH_ROWS};
use crate::attach::msg::{ByeReason, ClientMsg, ErrorCode, Role};

const TICK: Duration = Duration::from_millis(25);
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
const RECONNECT_BASE: Duration = Duration::from_millis(100);
const RECONNECT_MAX: Duration = Duration::from_secs(1);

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
    pub runtime_dir: PathBuf,
    pub name: String,
    pub sock: PathBuf,
    pub opts: ComposeOpts,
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

fn write_terminal(bytes: &[u8]) {
    let mut o = io::stdout();
    let _ = o.write_all(bytes).and_then(|()| o.flush());
}

/// Runs the session until it ends; the terminal must already be in raw/alt-screen mode.
pub async fn run(target: &Target, link: Link<UnixStream>) -> Outcome {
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
    let mut pending: Option<String> = skew_notice(&link.info.host_version);
    loop {
        match drive(&mut term, &mut events, &mut signals, &mut screen, &mut link, pending.take()).await {
            Drive::Exit(o) => return o,
            Drive::Lost { why, deliberate } => {
                let old_pid = link.info.host_pid;
                match reconnect(&mut term, &mut events, &mut signals, &mut screen, target, &why, deliberate).await {
                    Ok(l) => {
                        let restarted = restart_notice(deliberate, old_pid, l.info.host_pid);
                        if restarted.is_some() {
                            write_terminal(b"\x07"); // a crashed host that came back is worth a bell
                        }
                        pending = match (restarted, skew_notice(&l.info.host_version)) {
                            (Some(r), Some(k)) => Some(format!("{r} | {k}")),
                            (r, k) => r.or(k),
                        };
                        link = l;
                    }
                    Err(o) => return o,
                }
            }
        }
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

async fn drive(term: &mut Term, events: &mut EventStream, signals: &mut Signals, screen: &mut Screen, link: &mut Link<UnixStream>, first_notice: Option<String>) -> Drive {
    let mut queue = EventQueue::new();
    let mut tick = tokio::time::interval(TICK);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut notice: Option<(String, Instant, Duration)> = first_notice.map(|m| (m, Instant::now(), LONG_NOTICE_TTL));
    let mut last_ping = Instant::now();
    let mut ping_n = 0u64;
    let mut dirty = true;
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
        let lost: String = tokio::select! {
            _ = signals.hup.recv() => return Drive::Exit(out(EXIT_DETACHED, "")),
            _ = signals.term.recv() => return Drive::Exit(out(EXIT_DETACHED, "")),
            ev = events.next() => {
                match ev {
                    Some(Ok(ev)) => {
                        if matches!(ev, Event::Resize(..)) {
                            let _ = term.autoresize();
                            dirty = true;
                        }
                        match translate(&ev, pixel_size()) {
                            Ok(list) => list.into_iter().for_each(|e| { queue.push(e); }),
                            Err(Dropped::PasteTooLarge) => say!("paste too large: dropped"),
                            Err(Dropped::Unmappable) => {}
                        }
                        if let Err(e) = flush(link, &mut queue).await { e.to_string() } else { continue }
                    }
                    // The terminal is gone (closed window, hangup): nothing to draw on, nothing to keep.
                    Some(Err(_)) | None => return Drive::Exit(out(EXIT_DETACHED, "")),
                }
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
        return Drive::Lost { why: lost, deliberate: false };
    }
}

/// Sends every queued event the pacer allows.
async fn flush(link: &mut Link<UnixStream>, queue: &mut EventQueue) -> Result<(), LinkError> {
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
async fn reconnect(term: &mut Term, events: &mut EventStream, signals: &mut Signals, screen: &mut Screen, target: &Target, why: &str, deliberate: bool) -> Result<Link<UnixStream>, Outcome> {
    let window = if deliberate { SHUTDOWN_GRACE } else { RECONNECT_WINDOW };
    let start = Instant::now();
    let mut attempt = 0u32;
    let mut size = terminal_size();
    loop {
        let text = format!("host unavailable ({why}); reconnecting... Ctrl-C to quit");
        let _ = term.draw(|f| blit(f, screen, Some(&text)));
        let gone = !host_may_return(&target.runtime_dir, &target.name);
        if attempt > 0 || gone {
            match connect_unix_with(&target.sock, Role::Rw, size.0, size.1, Some(&target.opts)).await {
                Ok(l) => return Ok(l),
                Err(e @ (LinkError::Refused(_) | LinkError::Host(..) | LinkError::Handshake(_) | LinkError::HostTooOld { .. })) => return Err(out(EXIT_REFUSED, e.to_string())),
                Err(_) => {}
            }
        }
        if gone {
            let msg = if deliberate {
                "host ended".to_string()
            } else if crate::thin::ensure::host_crash_looped(&target.runtime_dir, &target.name) {
                format!("the host crashed repeatedly and was NOT restarted (crash-loop breaker); run `bilterm daemon start {}` to try again", target.name)
            } else {
                "the host is no longer running".to_string()
            };
            return Err(out(if deliberate { EXIT_DETACHED } else { EXIT_IO }, msg));
        }
        if start.elapsed() >= window {
            return Err(out(EXIT_IO, format!("lost connection to the host ({why}) and it did not come back")));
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
