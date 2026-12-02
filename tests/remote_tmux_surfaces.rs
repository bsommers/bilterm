//! Remote tmux manager surfaces: `tmux.list` / `tmux.op` RPC, MCP `bilterm_tmux`, `bilterm tmux`
//! CLI and the colon path all reach the same `Action::RemoteTmux` (UNI-R01). Headless; the links
//! use a fake connector shared by every slot.

use std::collections::VecDeque;
use std::io;
use std::sync::{Arc, Mutex};

use bilterm::api::{AutomationControlPlane, JsonValue, RPC_METHODS};
use bilterm::cli::{CliEnv, parse as cli_parse};
use bilterm::tmux::TmuxControlSubprocess;
use bilterm::tmux::link::{DriverPoll, LinkConnector, LinkDriver, LinkTarget, LinkTransport};
use bilterm::wm::WindowManager;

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

fn j(raw: &str) -> JsonValue {
    JsonValue::parse(raw).unwrap_or_else(|| panic!("bad json {raw}"))
}

fn plane_with_two_live_remotes() -> (AutomationControlPlane, Remote, Remote) {
    let mut p = AutomationControlPlane::new_headless(24, 80);
    let hub = Hub::default();
    p.wm.set_link_connector(Box::new(hub.clone()));
    p.wm.connect_ssh_tmux("me@alpha", "main", vec![]).unwrap();
    p.wm.connect_ssh_tmux("me@beta", "ops", vec![]).unwrap();
    let mut a = hub.take("me@alpha", "main");
    let mut b = hub.take("me@beta", "ops");
    bring_up(&mut p.wm, &mut a, 3, 1000);
    bring_up(&mut p.wm, &mut b, 7, 2000);
    (p, a, b)
}

fn text_of(v: &JsonValue, k: &str) -> String {
    v.get(k).and_then(JsonValue::as_str).unwrap_or_default().to_string()
}

#[test]
fn rpc_methods_are_registered() {
    assert!(RPC_METHODS.contains(&"tmux.list") && RPC_METHODS.contains(&"tmux.op"));
}

#[test]
fn rpc_op_matches_the_colon_path_and_stays_on_the_addressed_remote() {
    let (mut p, mut a, mut b) = plane_with_two_live_remotes();
    let r = p
        .dispatch_method("tmux.op", &j(r#"{"op":"new_window","remote":"me@alpha","name":"logs"}"#))
        .unwrap();
    assert_eq!(text_of(&r, "command"), ":tmux new-window -r me@alpha -n logs");
    p.dispatch_method("wm.command", &j(r#"{"command":":tmux new-window -r me@alpha -n logs"}"#)).unwrap();
    p.wm.tick_tmux_link(5000);
    let ca = a.cmds();
    assert_eq!(ca.iter().filter(|c| c.as_str() == "new-window -n \"logs\"\n").count(), 2, "{ca:?}");
    assert!(b.cmds().is_empty());
    // MCP verb names (`action`) work for tmux.op too.
    p.dispatch_method("tmux.op", &j(r#"{"action":"kill_window","remote":"me@beta","window":"@2"}"#)).unwrap();
    p.wm.tick_tmux_link(5100);
    assert!(b.cmds().contains(&"kill-window -t @2\n".to_string()));
    assert!(a.cmds().is_empty());
}

#[test]
fn rpc_errors_are_specific_and_send_nothing() {
    let (mut p, mut a, mut b) = plane_with_two_live_remotes();
    for (params, needle) in [
        (r#"{"op":"nope"}"#, "op must be one of"),
        (r#"{"op":"new_window","name":"a;b"}"#, "invalid tmux window name"),
        (r#"{"op":"new_session","name":"a b"}"#, "invalid tmux session name"),
        (r#"{"op":"kill_window","remote":"me@alpha"}"#, "window is required"),
        (r#"{"op":"kill_session","remote":"me@alpha"}"#, "needs -s"),
        (r#"{"op":"new_window","remote":"ghost"}"#, "no tmux link"),
        (r#"{}"#, "action is required"),
        (r#"{"op":"new_window","name":"x\u0007"}"#, "control characters"),
    ] {
        let e = p.dispatch_method("tmux.op", &j(params)).unwrap_err();
        assert!(e.contains(needle), "{params}: {e}");
    }
    p.wm.tick_tmux_link(5000);
    assert!(a.cmds().is_empty() && b.cmds().is_empty());
}

#[test]
fn rpc_list_returns_both_remotes_and_asks_them_to_refresh() {
    let (mut p, mut a, mut b) = plane_with_two_live_remotes();
    let r = p.dispatch_method("tmux.list", &j("{}")).unwrap();
    let remotes = r.get("data").and_then(|d| d.get("remotes")).and_then(JsonValue::as_array).unwrap();
    assert_eq!(remotes.len(), 2);
    p.wm.tick_tmux_link(3000);
    assert!(a.cmds().iter().any(|c| c.starts_with("list-sessions")));
    assert!(b.cmds().iter().any(|c| c.starts_with("list-sessions")));
    a.reply(&["$1 1 1 main"]);
    a.reply(&["$1 @1 0 1 1 sh"]);
    b.reply(&["$1 1 1 ops"]);
    b.reply(&["$1 @2 0 1 1 logs"]);
    p.wm.tick_tmux_link(3100);
    let r = p.dispatch_method("tmux.list", &j(r#"{"remote":"me@beta"}"#)).unwrap();
    let remotes = r.get("data").and_then(|d| d.get("remotes")).and_then(JsonValue::as_array).unwrap();
    assert_eq!(remotes.len(), 1);
    assert_eq!(text_of(&remotes[0], "remote"), "me@beta");
    let wins = remotes[0].get("sessions").and_then(JsonValue::as_array).unwrap()[0]
        .get("windows_list")
        .and_then(JsonValue::as_array)
        .unwrap()
        .len();
    assert_eq!(wins, 1);
}

#[test]
fn mcp_tool_lists_and_calls_through() {
    let (mut p, mut a, _b) = plane_with_two_live_remotes();
    let tools = p
        .handle_mcp_line(r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#)
        .map(|l| j(&l))
        .unwrap();
    let names: Vec<String> = tools
        .get("result")
        .and_then(|r| r.get("tools"))
        .and_then(JsonValue::as_array)
        .unwrap()
        .iter()
        .map(|t| text_of(t, "name"))
        .collect();
    assert!(names.contains(&"bilterm_tmux".to_string()));
    let call = r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"bilterm_tmux","arguments":{"action":"new_window","remote":"me@alpha"}}}"#;
    let resp = j(&p.handle_mcp_line(call).unwrap());
    assert_eq!(resp.get("result").and_then(|r| r.get("isError")).and_then(JsonValue::as_bool), Some(false));
    p.wm.tick_tmux_link(4000);
    assert!(a.cmds().contains(&"new-window\n".to_string()));
    let bad = r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"bilterm_tmux","arguments":{"action":"explode"}}}"#;
    let resp = j(&p.handle_mcp_line(bad).unwrap());
    assert_eq!(resp.get("result").and_then(|r| r.get("isError")).and_then(JsonValue::as_bool), Some(true));
}

#[test]
fn cli_subcommand_lowers_to_the_rpc_methods() {
    let env = CliEnv::default();
    let parse = |args: &[&str]| cli_parse(&args.iter().map(|s| s.to_string()).collect::<Vec<_>>(), &env);
    let c = parse(&["tmux", "list", "--remote", "me@alpha"]).unwrap();
    assert_eq!(c.method, "tmux.list");
    assert_eq!(text_of(&c.params, "remote"), "me@alpha");
    let c = parse(&["tmux", "new-window", "--remote", "me@alpha", "--name", "logs"]).unwrap();
    assert_eq!((c.method.as_str(), text_of(&c.params, "op").as_str(), text_of(&c.params, "name").as_str()), ("tmux.op", "new_window", "logs"));
    let c = parse(&["tmux", "new-session", "work", "--detach"]).unwrap();
    assert_eq!(c.params.get("detach").and_then(JsonValue::as_bool), Some(true));
    let c = parse(&["tmux", "attach", "me@beta", "ops"]).unwrap();
    assert_eq!((text_of(&c.params, "remote").as_str(), text_of(&c.params, "session").as_str()), ("me@beta", "ops"));
    let c = parse(&["tmux", "rename-window", "@4", "my", "win"]).unwrap();
    assert_eq!((text_of(&c.params, "window").as_str(), text_of(&c.params, "name").as_str()), ("@4", "my win"));
    assert!(parse(&["tmux"]).is_err());
    assert!(parse(&["tmux", "bogus"]).is_err());
    // The CLI's op names are accepted by the RPC.
    let (mut p, mut a, _b) = plane_with_two_live_remotes();
    let c = parse(&["tmux", "new-window", "--remote", "me@alpha"]).unwrap();
    p.dispatch_method(&c.method, &c.params).unwrap();
    p.wm.tick_tmux_link(4000);
    assert!(a.cmds().contains(&"new-window\n".to_string()));
}
