//! Remote tmux manager: several ssh-tmux links at once, additional windows/panes/sessions on a
//! remote, inventory and the commands every surface lowers to.
//!
//! Headless `WindowManager` + a fake `LinkConnector` shared by every slot; time advances only
//! through `tick_tmux_link(ms)`.

use std::collections::VecDeque;
use std::io;
use std::sync::{Arc, Mutex};

use bilterm::action::Action;
use bilterm::colon_command::parse_colon_command;
use bilterm::pane::PaneId;
use bilterm::tmux::TmuxControlSubprocess;
use bilterm::tmux::link::{
    DriverPoll, LinkConnector, LinkDriver, LinkState, LinkTarget, LinkTransport,
};
use bilterm::wm::WindowManager;
use bilterm::wm::tmux_manage_cmd::{RemoteRef, RemoteTmuxOp};

type LineTx = tokio::sync::mpsc::UnboundedSender<String>;
type CmdRx = tokio::sync::mpsc::UnboundedReceiver<String>;

struct Quiet;
impl LinkDriver for Quiet {
    fn pump(&mut self) -> DriverPoll {
        DriverPoll::default()
    }
    fn write_raw(&mut self, _: &[u8]) -> io::Result<()> {
        Ok(())
    }
    fn resize(&mut self, _: u16, _: u16) {}
    fn kill(&mut self) {}
}

struct Remote {
    dest: String,
    session: String,
    tx: Option<LineTx>,
    rx: CmdRx,
    block: u64,
}

impl Remote {
    fn tx(&self) -> &LineTx {
        self.tx.as_ref().expect("transport still open")
    }

    fn feed(&self, lines: &[&str]) {
        for l in lines {
            self.tx().send((*l).to_string()).unwrap();
        }
    }

    /// A correlated reply block with body `lines`.
    fn reply(&mut self, lines: &[&str]) {
        self.block += 1;
        let n = self.block;
        self.feed(&[&format!("%begin 9 {n} 1")]);
        self.feed(lines);
        self.feed(&[&format!("%end 9 {n} 1")]);
    }

    fn cmds(&mut self) -> Vec<String> {
        let mut out = Vec::new();
        while let Ok(c) = self.rx.try_recv() {
            out.push(c);
        }
        out
    }
}

#[derive(Clone, Default)]
struct Hub(Arc<Mutex<VecDeque<Remote>>>);

impl LinkConnector for Hub {
    fn connect(&mut self, target: &LinkTarget, _size: (u16, u16)) -> io::Result<LinkTransport> {
        let (cmd_tx, cmd_rx) = tokio::sync::mpsc::unbounded_channel::<String>();
        let (line_tx, line_rx) = tokio::sync::mpsc::unbounded_channel::<String>();
        let control = TmuxControlSubprocess::from_channels(&target.session, cmd_tx, line_rx);
        self.0.lock().unwrap().push_back(Remote {
            dest: target.dest().to_string(),
            session: target.session.clone(),
            tx: Some(line_tx),
            rx: cmd_rx,
            block: 100,
        });
        Ok(LinkTransport { control, driver: Some(Box::new(Quiet)) })
    }

    fn boxed_clone(&self) -> Option<Box<dyn LinkConnector>> {
        Some(Box::new(self.clone()))
    }
}

impl Hub {
    fn take(&self, dest: &str, session: &str) -> Remote {
        let mut g = self.0.lock().unwrap();
        let i = g.iter().position(|r| r.dest == dest && r.session == session).expect("spawned transport");
        g.remove(i).unwrap()
    }

    fn spawned(&self) -> usize {
        self.0.lock().unwrap().len()
    }
}

fn wm_with_hub() -> (WindowManager, Hub) {
    let mut wm = WindowManager::new_headless(24, 80);
    let hub = Hub::default();
    wm.set_link_connector(Box::new(hub.clone()));
    (wm, hub)
}

/// Brings a freshly spawned remote to `Connected` + hydrated with one tmux pane `%tmux_pane`.
fn bring_up(wm: &mut WindowManager, r: &mut Remote, tmux_pane: usize, t: u64) {
    r.feed(&[
        "%begin 1 1 0",
        "%end 1 1 0",
        &format!("%session-changed $1 {}", r.session),
        &format!("%layout-change @1 b25d,160x48,0,0,{tmux_pane}"),
    ]);
    wm.tick_tmux_link(t);
    wm.tick_tmux_link(t + 300);
    // hydrate batch: refresh-client, pane states, capture-pane
    let batch = r.cmds();
    assert!(batch.iter().any(|c| c.starts_with("capture-pane")), "{batch:?}");
    r.reply(&[]); // refresh-client
    r.reply(&["prompt$"]); // capture-pane
    wm.tick_tmux_link(t + 320);
    // pause-after + keep-session replies
    assert_eq!(r.cmds().len(), 2);
    r.reply(&[]);
    r.reply(&[]);
    wm.tick_tmux_link(t + 340);
}

fn state_of(wm: &WindowManager, dest: &str) -> String {
    wm.tmux_link_summaries().into_iter().find(|s| s.dest.as_deref() == Some(dest)).map(|s| s.state.to_string()).unwrap()
}

fn pane_of(wm: &WindowManager, dest: &str) -> PaneId {
    wm.tmux_link_summaries().into_iter().find(|s| s.dest.as_deref() == Some(dest)).and_then(|s| s.primary_pane).unwrap()
}

fn two_remotes() -> (WindowManager, Hub, Remote, Remote) {
    let (mut wm, hub) = wm_with_hub();
    wm.connect_ssh_tmux("me@alpha", "main", vec![]).unwrap();
    wm.connect_ssh_tmux("me@beta", "ops", vec![]).unwrap();
    assert_eq!(hub.spawned(), 2);
    let mut a = hub.take("me@alpha", "main");
    let mut b = hub.take("me@beta", "ops");
    bring_up(&mut wm, &mut a, 3, 1000);
    bring_up(&mut wm, &mut b, 7, 2000);
    (wm, hub, a, b)
}

#[test]
fn two_remotes_run_concurrently_with_separate_identity() {
    let (mut wm, _hub, mut a, mut b) = two_remotes();
    assert_eq!(state_of(&wm, "me@alpha"), "connected");
    assert_eq!(state_of(&wm, "me@beta"), "connected");
    let (pa, pb) = (pane_of(&wm, "me@alpha"), pane_of(&wm, "me@beta"));
    assert_ne!(pa, pb);
    assert!(wm.pane(pa).unwrap().title().contains("me@alpha/main"));
    assert!(wm.pane(pb).unwrap().title().contains("me@beta/ops"));

    // Output of one remote never lands in the other's pane.
    a.feed(&["%output %3 ALPHA_ONLY\\015\\012"]);
    b.feed(&["%output %7 BETA_ONLY\\015\\012"]);
    wm.tick_tmux_link(3000);
    assert!(wm.pane(pa).unwrap().vt().contents().contains("ALPHA_ONLY"));
    assert!(!wm.pane(pa).unwrap().vt().contents().contains("BETA_ONLY"));
    assert!(wm.pane(pb).unwrap().vt().contents().contains("BETA_ONLY"));

    // Typing in each pane reaches only its own remote.
    wm.pane_mut(pa).unwrap().submit_command("ls").unwrap();
    wm.pane_mut(pb).unwrap().submit_command("pwd").unwrap();
    wm.tick_tmux_link(3100);
    let ca = a.cmds();
    let cb = b.cmds();
    assert!(ca.iter().any(|c| c.starts_with("send-keys -t %3 ")), "{ca:?}");
    assert!(cb.iter().any(|c| c.starts_with("send-keys -t %7 ")), "{cb:?}");
    assert!(!ca.iter().any(|c| c.contains("%7")) && !cb.iter().any(|c| c.contains("%3")));
}

#[test]
fn one_remote_dropping_reconnects_without_touching_the_other() {
    let (mut wm, hub, mut a, b) = two_remotes();
    drop(a.tx.take()); // EOF: a transient loss, retried by the link
    wm.tick_tmux_link(5000);
    assert_ne!(state_of(&wm, "me@alpha"), "connected");
    assert_eq!(state_of(&wm, "me@beta"), "connected");
    // beta keeps working while alpha is down
    b.feed(&["%output %7 STILL_UP\\015\\012"]);
    wm.tick_tmux_link(5100);
    assert!(wm.pane(pane_of(&wm, "me@beta")).unwrap().vt().contents().contains("STILL_UP"));
    // alpha retries by itself and gets a new transport
    wm.tick_tmux_link(6100);
    wm.tick_tmux_link(36_000);
    assert!(hub.spawned() >= 1, "alpha reconnected through the shared connector");
    let a2 = hub.take("me@alpha", "main");
    assert_eq!(a2.dest, "me@alpha");
}

#[test]
fn new_window_split_and_session_ops_go_to_the_addressed_remote_only() {
    let (mut wm, hub, mut a, mut b) = two_remotes();
    let at = RemoteRef::new(Some("me@alpha"), None);
    wm.remote_tmux_exec(&RemoteTmuxOp::NewWindow { at: at.clone(), name: Some("logs".into()) }).unwrap();
    wm.remote_tmux_exec(&RemoteTmuxOp::KillWindow { at: at.clone(), window: 4 }).unwrap();
    wm.remote_tmux_exec(&RemoteTmuxOp::RenameWindow { at: at.clone(), window: 4, new: "x y".into() }).unwrap();
    wm.remote_tmux_exec(&RemoteTmuxOp::SelectWindow { at: at.clone(), window: 4 }).unwrap();
    wm.remote_tmux_exec(&RemoteTmuxOp::NewSession {
        remote: Some("me@alpha".into()),
        name: "scratch".into(),
        detach: true,
    })
    .unwrap();
    wm.remote_tmux_exec(&RemoteTmuxOp::KillSession { at: RemoteRef::new(Some("me@alpha"), Some("scratch")) })
        .unwrap();
    wm.remote_tmux_exec(&RemoteTmuxOp::RenameSession {
        at: RemoteRef::new(Some("me@alpha"), Some("scratch")),
        new: "tmp".into(),
    })
    .unwrap();
    wm.tick_tmux_link(4000);
    let ca = a.cmds();
    assert!(ca.contains(&"new-window -n \"logs\"\n".to_string()), "{ca:?}");
    assert!(ca.contains(&"kill-window -t @4\n".to_string()));
    assert!(ca.contains(&"rename-window -t @4 \"x y\"\n".to_string()));
    assert!(ca.contains(&"select-window -t @4\n".to_string()));
    assert!(ca.contains(&"new-session -d -s \"scratch\"\n".to_string()));
    assert!(ca.contains(&"kill-session -t \"=scratch\"\n".to_string()));
    assert!(ca.contains(&"rename-session -t \"=scratch\" \"tmp\"\n".to_string()));
    assert!(b.cmds().is_empty(), "nothing leaks to the other remote");

    // Split goes through the focused remote pane.
    let pb = pane_of(&wm, "me@beta");
    wm.focus_and_raise(pb);
    wm.remote_tmux_exec(&RemoteTmuxOp::Split { horizontal: true }).unwrap();
    wm.tick_tmux_link(4100);
    assert!(b.cmds().iter().any(|c| c.starts_with("split-window") && c.contains("%7")));
    assert!(a.cmds().is_empty());

    // New session with attach opens a third link on the same host as a separate slot.
    wm.remote_tmux_exec(&RemoteTmuxOp::NewSession { remote: Some("me@alpha".into()), name: "work".into(), detach: false })
        .unwrap();
    assert_eq!(wm.tmux_link_summaries().len(), 3);
    assert_eq!(hub.spawned(), 1);
}

#[test]
fn bad_names_and_unlinked_remotes_are_refused_before_any_command() {
    let (mut wm, _hub, mut a, mut b) = two_remotes();
    let at = RemoteRef::new(Some("me@alpha"), None);
    for bad in ["a;kill-server", "a\"b", "-x", "", "a\nb"] {
        assert!(wm.remote_tmux_exec(&RemoteTmuxOp::NewWindow { at: at.clone(), name: Some(bad.into()) }).is_err(), "{bad:?}");
        assert!(wm.remote_tmux_exec(&RemoteTmuxOp::RenameWindow { at: at.clone(), window: 1, new: bad.into() }).is_err());
    }
    for bad in ["a b", "a;b", "a:b", "", "x.y"] {
        assert!(wm.remote_tmux_exec(&RemoteTmuxOp::NewSession { remote: None, name: bad.into(), detach: true }).is_err());
    }
    assert!(wm.remote_tmux_exec(&RemoteTmuxOp::NewWindow { at: RemoteRef::new(Some("nobody"), None), name: None }).is_err());
    wm.tick_tmux_link(4000);
    assert!(a.cmds().is_empty() && b.cmds().is_empty());
}

#[test]
fn inventory_refresh_builds_the_remotes_sessions_windows_tree() {
    let (mut wm, _hub, mut a, mut b) = two_remotes();
    // Nothing is asked until something wants the inventory (plain links stay quiet).
    wm.tick_tmux_link(3000);
    assert!(a.cmds().is_empty() && b.cmds().is_empty());

    assert_eq!(wm.request_tmux_inventory(None), 2);
    wm.tick_tmux_link(3100);
    let (ca, cb) = (a.cmds(), b.cmds());
    assert_eq!(ca.len(), 2, "{ca:?}");
    assert!(ca[0].starts_with("list-sessions") && ca[1].starts_with("list-windows -a"));
    assert!(cb[0].starts_with("list-sessions"));
    a.reply(&["$1 2 1 main", "$2 1 0 scratch"]);
    a.reply(&["$1 @1 0 1 1 sh", "$1 @4 1 0 2 vim", "$2 @9 0 1 1 top"]);
    b.reply(&["$1 1 1 ops"]);
    b.reply(&["$1 @2 0 1 1 logs"]);
    wm.tick_tmux_link(3200);

    let tree = wm.tmux_tree();
    let ra = tree.remotes.iter().find(|r| r.remote == "me@alpha").unwrap();
    let rb = tree.remotes.iter().find(|r| r.remote == "me@beta").unwrap();
    assert_eq!(ra.sessions.len(), 2);
    assert_eq!(ra.sessions[0].windows.len(), 2);
    assert_eq!(ra.sessions[0].windows[1].name, "vim");
    assert_eq!(rb.sessions.len(), 1);
    assert_eq!(rb.sessions[0].windows[0].name, "logs");
    assert_eq!(ra.sessions[0].linked, Some("connected"));
    assert_eq!(ra.sessions[1].linked, None);

    // A window event on alpha re-asks alpha only (debounced), never beta.
    a.feed(&["%window-add @10"]);
    wm.tick_tmux_link(3300);
    wm.tick_tmux_link(3700);
    assert!(a.cmds().iter().any(|c| c.starts_with("list-sessions")));
    assert!(b.cmds().is_empty());
}

#[test]
fn renaming_the_attached_session_keeps_reconnect_pointing_at_it() {
    let (mut wm, _hub, a, _b) = two_remotes();
    a.feed(&["%session-renamed $1 renamed"]);
    wm.request_tmux_inventory(Some("me@alpha"));
    wm.tick_tmux_link(3000);
    let s = wm.tmux_link_summaries().into_iter().find(|s| s.dest.as_deref() == Some("me@alpha")).unwrap();
    assert_eq!(s.session.as_deref(), Some("renamed"));
}

#[test]
fn detach_one_remote_leaves_the_other_connected() {
    let (mut wm, _hub, _a, _b) = two_remotes();
    wm.remote_tmux_exec(&RemoteTmuxOp::Detach { at: RemoteRef::new(Some("me@alpha"), None) }).unwrap();
    assert_eq!(state_of(&wm, "me@alpha"), "detached");
    assert_eq!(state_of(&wm, "me@beta"), "connected");
    assert!(matches!(wm.tmux_link_summaries().len(), 2));
    let _ = LinkState::Idle;
}

#[test]
fn colon_forms_round_trip_to_the_same_action() {
    let ops = [
        RemoteTmuxOp::List { remote: Some("me@alpha".into()) },
        RemoteTmuxOp::Refresh { remote: None },
        RemoteTmuxOp::NewWindow { at: RemoteRef::new(Some("me@alpha"), Some("main")), name: Some("logs".into()) },
        RemoteTmuxOp::Split { horizontal: false },
        RemoteTmuxOp::NewSession { remote: Some("me@alpha".into()), name: "w".into(), detach: true },
        RemoteTmuxOp::Attach { remote: "me@beta".into(), session: Some("ops".into()) },
        RemoteTmuxOp::Detach { at: RemoteRef::new(Some("me@alpha"), None) },
        RemoteTmuxOp::KillSession { at: RemoteRef::new(None, Some("s")) },
        RemoteTmuxOp::KillWindow { at: RemoteRef::default(), window: 3 },
        RemoteTmuxOp::RenameSession { at: RemoteRef::new(None, Some("s")), new: "t".into() },
        RemoteTmuxOp::RenameWindow { at: RemoteRef::default(), window: 3, new: "a b".into() },
        RemoteTmuxOp::SelectWindow { at: RemoteRef::default(), window: 3 },
        RemoteTmuxOp::Toggle,
        RemoteTmuxOp::Move(-1),
        RemoteTmuxOp::Select(4),
        RemoteTmuxOp::KillSel,
    ];
    for op in ops {
        let colon = op.colon_form();
        let parsed = parse_colon_command(&colon).unwrap_or_else(|| panic!("no parse: {colon}")).unwrap();
        assert_eq!(parsed, Action::RemoteTmux(op), "{colon}");
    }
}
