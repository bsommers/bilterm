# Design: Thin-Client UI (UI as a pure attach client of one long-lived host)

Status: PROPOSAL (no code). Parent: `docs/plans/session-host-architecture.md` (section "Auto-reattach", the "thin client" end state), issues #211 and #93.
Baseline: `origin/main` @ dea01a4 (#210 quit hand-off, #215 auto-reattach, #218 adopt-all + stable `BILTERM_SOCKET`).

Owner requirement: everything keeps rocking and rolling in the background all the time. Quitting bilterm at most stops the UI (GUI or TUI); nothing else is stopped or signalled. Today that holds for a clean quit only. A UI crash, SIGKILL, OOM kill or terminal close still ends every terminal, because after reattach the UI process owns the PTYs again.

## 1. Current state

### 1.1 What the host side already provides

| Capability | Where | Notes |
|---|---|---|
| Session host: headless `WindowManager` whose panes own real PTYs | `bilterm --headless --host-ptys` (`src/main.rs`, `src/wm/host_mode.rs`, `src/api/host_tick.rs`) | `host_ptys` flag; `new_host`; JSON-RPC unix socket; `host-<name>.state` record |
| Supervisor, restart policy, limits, RSS | `src/daemon/{supervise,supervisor,restart_policy,limits,rss}.rs` | `ensure_started_opts(.., RestartMode::OnCrash, .., host_ptys)` already spawns a supervised host; crash-loop breaker |
| Attach protocol v1 | `src/attach/*` (`frame.rs`, `msg.rs`, `conn.rs`, `hub.rs`, `diff.rs`, `size_owner.rs`) | `BTHS` frames; `Hello`/`Attach`/`Input`/`Act`/`Resize`/`Ack`; host sends `Layout`, `Snapshot`, `Delta`, `Scrollback`, `Clipboard*`, `Bell`, `Title`, `Exit`; per-client row-hash diff; lag => full resync; rw/ro roles; latest-rw-wins resize (`Action::AttachResize`); `ClientKind::{Tui,Gui,Ctl}` already in `Hello` |
| `bilterm attach <host\|socket> [--ro]` | `src/attach/client/*` | Single-pane ratatui viewer of one pane + status line; `Ctrl-] d/n/p` |
| Inspect / kick | `attach.clients`, `attach.kick`, `:daemon attach` | host side registry (`src/attach/registry.rs`) |
| Live PTY hand-over host-to-host | `src/daemon/transfer/*`, `src/daemon/restart_live.rs`, `daemon restart --live`, `--takeover` | `SCM_RIGHTS`, stage/commit/rollback, same PIDs; spike findings in `docs/plans/session-handover-spike.md` (reader quiesce, macOS no-close-before-ACK, child exit status unknown after hand-over) |
| Quit hand-off + auto-reattach + adopt all keepers | `src/daemon/quit_handoff.rs`, `src/wm/exit_handoff.rs`, `src/daemon/auto_reattach.rs` | UI pushes PTYs to `kept-<pid>` on quit, pulls them back on start |
| Stable control socket for shells | `src/api/stable_socket.rs` | `<runtime>/stable/<id>.sock` symlink to the current owner's socket |
| Layout journal | `src/wm/journal.rs` (`PERS-01/02`) | session tree, geometry, cwd, scrollback tails; restore respawns shells |

Gap in the protocol: the attach `Layout` is only `{panes: [{id,title,rows,cols,read_only}], z_order, active}` (`src/attach/layout.rs`). There are no split-tree geometry, window chrome, modals, drawer, menus, HUD, selection, or WM key/mouse events. `Input` is raw bytes to one pane and `Act` is a colon command, so WM-level keybindings (leader keys, F-keys, mouse drag of windows, drawer, palette) are unreachable from an attach client. The attach client is a pane viewer, not a UI.

### 1.2 What the UI-process `WindowManager` owns today

The interactive process builds one `WindowManager` (`src/wm/mod.rs:202`, ~70 fields) and runs everything in it (`src/app.rs::run_loop`, `src/main.rs` interactive path, `src/ui/gui_window.rs` for GUI).

| Responsibility | Where | Host-owned target? |
|---|---|---|
| PTYs, child processes (`PtySession`, kills child on Drop) | `src/pty/mod.rs`, `src/pty/reader.rs`, `child_watch.rs` | host (P1 flag exists) |
| VT parsing, grid, graphics, modes, `VtParser` per `CompositePane` | `src/vt/mod.rs`, `src/vt/worker.rs`, `src/vt/graphics.rs` | host |
| Scrollback + governor | `src/vt/scrollback.rs`, `src/pane/scroll.rs`, `WindowManager.scrollback` | host |
| Sessions, windows, split tree, z-stack, zoom, layout mode, quick terminal | `wm/session*.rs`, `wm/split_tree.rs`, `wm/z_stack.rs`, `wm/window_manage*.rs`, `wm/quick_terminal.rs` | host |
| Selection, copy mode, prompt editor, history | `src/pane/{prompt_selection,copy_motion,prompt_editor,history_store}.rs` | host (selection is pane state; pointer events forwarded) |
| Keyboard/mouse routing and modals | `src/input/mod.rs::handle_wm_key_event` (ARCH-R01 <= 80 lines), `wm/key_mode.rs`, `wm/which_key_state.rs`, `wm/keyboard_focus.rs` | host, fed by forwarded events |
| Colon commands / Actions | `src/action.rs`, `src/colon_command/execute_wm.rs`, `WindowManager::apply` | host (already how daemon RPC works) |
| Rendering: ratatui composition and GUI painting | `src/ui/renderer.rs::render_workspace_with_cell_size`, `src/ui/gui_window.rs`, `src/ui/{chrome,oia,drawer,...}.rs` | host composes (TUI), client paints (GUI, later) |
| Agents tracker, Mission Control HUD, watchdog, traffic bus, agent mail | `wm/agent_state.rs`, `wm/agents_hud*.rs`, `wm/agent_watchdog.rs`, `wm/traffic.rs`, `wm/agent_mail*.rs` | host (must keep running with no UI) |
| API / MCP / RPC sockets | `src/api/live.rs` (UI binds `instances/<pid>.sock`, lends the live WM to `AutomationControlPlane`), `src/api/server.rs`, `http.rs`, `ws.rs`, `mcp.rs`; daemon uses the same plane via `run_headless_server_with_http` | host, stable path |
| Artifact Studio server, editor preview | `WindowManager.artifact_studio_server`, `src/editor/preview.rs`, `studio_web.rs` | host |
| Recording (per-pane + whole-workspace cast) | `src/vt/recording.rs`, `wm/recording_cap.rs`, `workspace_recorder` | host (needs a viewport when no client is attached) |
| Clipboard registry; OSC 52; system clipboard; image paste | `wm/clipboard_registry.rs`, `src/clipboard.rs`, `src/clipboard_image/`, `app.rs::flush_osc52_to_host` | registry host; system clipboard IO client |
| tmux `-CC` bridge, remote/SSH fleet | `src/tmux/*`, `wm/tmux_*.rs`, `src/remote/` | host (long-lived child processes) |
| Config, theme, fonts, key profile (`KeyEnv`: OS, surface, kitty protocol) | `src/config`, `src/ui/theme.rs`, `src/input/keyenv.rs` | config host; `KeyEnv` and font metrics are per client |
| Host terminal handling (raw mode, alt screen, mouse capture, kitty keyboard flags, bracketed paste, resize, SIGWINCH) | `src/main.rs`, `src/app.rs` | client |
| Quit hand-off / reattach / stable aliases | `daemon::{quit_handoff,auto_reattach}`, `api::stable_socket` | becomes unnecessary in thin mode; kept for in-process mode |

Net: roughly 95 percent of the state is already model state inside `WindowManager`, and `host_ptys` mode already runs that model without a UI. What is missing is (a) a way for a client to see the composed workspace and (b) a way to feed it WM-level input.

## 2. Target architecture

```
                         +-----------------------------------------------+
   per user, 1 process   |  bilterm host "main"  (setsid, supervised)    |
   (survives everything  |  WindowManager (host_ptys)                    |
   except host crash,    |  PTYs + children, VT, scrollback, sessions,   |
   logout, reboot)       |  agents/HUD, recording, tmux/ssh links        |
                         |  API/MCP/HTTP sockets, Artifact Studio        |
                         |  Compositor: WM -> ratatui Buffer per viewport|
                         +--+------------+------------+-----------+------+
                            | attach proto v2 (unix socket 0600 / named pipe)
              +-------------+      +-----+------+      +----------+
              | TUI client  |      | GUI client |      | ctl/MCP  |
              | raw mode,   |      | window,    |      | (RPC as  |
              | blit cells, |      | fonts, GPU,|      | today)   |
              | send events |      | send events|      +----------+
              +-------------+      +------------+
        (crash, SIGKILL, OOM, close terminal: host does not notice beyond a socket EOF)
```

### 2.1 Process model

One host per user (name `main`, runtime dir as today), supervised with `RestartMode::OnCrash`. The host is the whole `WindowManager`: all sessions live in it, as they do in one UI today. The protocol is host-addressed, so extra named hosts (the older plan's per-session fault domains, legacy `kept-*`, `default`) keep working and can be added later without a protocol change. Rejected for v1: host per session or per workspace. It multiplies processes and breaks cross-session features (fleet, clipboard registry, agent mail, session switching) for a fault-isolation benefit the owner has not asked for.

The host detaches fully from the launching terminal and session: spawned by the supervisor with `setsid`, stdio to a log file, and (Windows) `DETACHED_PROCESS | CREATE_BREAKAWAY_FROM_JOB`. Terminal close sends SIGHUP to the client only.

OOM: the client raises its own `oom_score_adj` (an unprivileged process may only raise it) so the kernel prefers the UI over the host. The host stays at the default and is under the supervisor's memory limits (`src/daemon/limits.rs`).

### 2.2 Who owns what

Host-owned (survives any client): everything in the table in 1.2 marked host, plus focus, active session, layout, theme/config, selection, scroll positions, modals/drawer/HUD state. In v1 the view is shared: all clients see the same workspace, tmux `attach` style (see open question 2).

Client-owned (dies with the client, is cheap to rebuild): terminal/window setup, input decoding (crossterm events or winit events), the viewport size and cell pixel size it reports, `KeyEnv` capabilities (kitty protocol, OS, surface), host-terminal clipboard read/write, host-terminal title/bell/cursor placement, image-paste capture, font rasterization and GPU surfaces (GUI), reconnect/backoff.

### 2.3 Protocol: reuse attach, add a composed-screen mode

Options for what the client receives:

| Option | Description | Latency | Multi-client | GUI | Scrollback | Verdict |
|---|---|---|---|---|---|---|
| A. Composed screen (zellij-like) | Host runs the existing ratatui renderer for the client viewport, sends row-diffed cells + cursor | one local hop; compose cost on host, only when dirty | trivial (same frame to all, resize owner decides) | cell-only; images/video/pixel canvases need a side channel | host, as today | **Chosen for v1 (TUI)** |
| B. Per-pane grids + layout model (today's attach, extended) | Client re-implements layout/chrome/modals from a rich model | lowest bandwidth | needs per-client layout state | natural fit for native GUI chrome | host | Right long-term for GUI; large because chrome/modals/drawer code in `src/ui/*` assumes a live `WindowManager` |
| C. Raw PTY bytes to client-side VT (wezterm domain style) | Client runs its own VT | lowest latency | each client has its own scrollback; resync/ownership problems after reattach | good | duplicated, diverges | Rejected: reattach correctness is the reason the host owns VT (existing plan section 4) |
| D. Replica `WindowManager` in client | Replicate the model | n/a | n/a | n/a | n/a | Rejected: ~70 fields, nondeterministic sync |
| E. Per-pane PTY holder (dtach/abduco) | Tiny holder per pane, UI keeps the model | n/a | n/a | n/a | lost | Rejected as the end state: shells survive but agents HUD, API, recording, scrollback, layout stop with the UI. Does not meet "everything rocking and rolling". |

Design: attach protocol **v2** (`ATTACH_PROTO_VERSION` bump; `handshake.rs` already negotiates `[min,max]` and refuses cleanly). Additions, all optional and capability-gated in `Hello.caps`:

- `Hello.caps += "compose"`; `Attach{session:"@screen"}` selects composed mode. The composed workspace is delivered as one virtual pane (reserved `PaneId::SCREEN = 0`) reusing `WireGrid` run-length rows, per-client row-hash diff, `seq`/`gen`, `Ack`, lag => resync, and `OutQueue` byte caps unchanged. Cursor position/shape/visibility and title ride in the grid body.
- `ClientMsg::Event{ ev }` carrying `Key`, `Mouse`, `Paste`, `Focus`, `Resize{cols,rows,px_w,px_h}` in a stable serde form, size-capped and rate-limited like `Input`. The host feeds them through the same entry points the in-process loop calls (`handle_wm_key_event`, mouse handlers, `Action::AttachResize`). Because the host runs the identical code, in-process and thin behavior cannot drift.
- `ClientMsg::Env{ allowlisted vars }` (DISPLAY, WAYLAND_DISPLAY, SSH_AUTH_SOCK, TERM_PROGRAM, COLORTERM, XDG_*): the host was started in the background, so new panes spawned for this client need the client's environment. Applied to new-pane spawn only, never to existing shells; names allowlisted.
- `ClientMsg::ClientInfo{ KeyEnv, cell px, color depth, graphics caps }`.
- `HostMsg::Surfaces` (sideband, later): bounded binary frames for sixel/kitty placements and media canvases, keyed by placement id; first needed for TUI image parity and required for GUI.
- Proto v1 clients (`bilterm attach`) keep working against a v2 host; the host serves each client at its negotiated version.

#### 2.3.1 As built in PR 2 (wire layer, `src/attach/`)

- Versioning: `ATTACH_PROTO_VERSION = 2`; the frame header carries the lowest version in which the message exists (`MsgType::min_proto`), so v1 message types stay stamped 1 and only `Event` (0x0a), `ClientInfo` (0x0b), `Env` (0x0c) are stamped 2. A v2 `Hello` is a v1-stamped frame (`proto_min 1, proto_max 2`), so a v1 host answers `HelloOk{proto:1}` and the client falls back; a v2 host answers a v1 client at proto 1. Header version 3+ is refused as before. `ConnConfig::max_proto` lets a host emulate an older build (used by the matrix tests).
- `compose` is on in `HelloOk.caps` only when proto >= 2, the client listed it, and the host has a compose sink and hub (`HostInfo.compose`; `None` in `attach::host` until PR 3 wires the compositor). Without it `@screen`, `Event`, `ClientInfo` and `Env` are soft errors (`bad_request`/`unknown_message`).
- `@screen`: `ClientSession::new_screen`; one `Layout` pane `{id: 0}` plus `Snapshot`/`Delta` for pane 0 (`SCREEN_PANE`), cursor and grid as for any pane, `"title"` in the snapshot/delta body (delta with no rows when only the title changes). The host publishes it with `AttachHub::publish_screen(Option<PaneFrame>)` (`PaneFrame::with_title`); the composer must bump the grid `generation` whenever any cell changes (the diff uses it as its cheap gate). `Published.frames` is now `Arc<HostFrames>`.
- `Event` is `{"t":"event","ev":{"k":"key"|"mouse"|"paste"|"focus"|"resize",...}}`; keys are one char, a named key (`enter`, `pageup`, ...) or `f1`..`f24` with a `mods` bitmask (shift 1, ctrl 2, alt 4, super 8, hyper 16, meta 32) and `kind` press/repeat/release; a paste is chunked at 8 KiB with `more` on all but the last (1 MiB total). A `Resize` event is applied through the size owner (same as `Resize`) and not forwarded; the rest go to `ComposeRequest` on the bounded sink PR 3 will drain.
- Limits and rates: see `src/attach/limits.rs` (`MAX_EVENTS_PER_SEC` 1000, burst 2000; paste bytes also drain the input byte bucket; `ClientInfo` + `Env` share 4/s, burst 8; env at most 32 vars, names allowlisted, values 4 KiB, no control chars). `ClientInfo`/`Env` are accepted before `Attach`; `Event` needs an `rw` attach; `Env` from an `ro` client is refused. 16 consecutive soft errors still drop a flooding client.

Resize and ownership with several clients: unchanged `attach::size_owner` policy (latest active `rw` wins, 150 ms debounce, clamp 500x200, `ro` never resizes and letterboxes). Composed frames are produced for the owner's viewport; smaller clients crop, larger clients letterbox. Input: only `rw` clients may send `Event`/`Input`/`Act`; broadcast of identical state to all.

Host-side render cost: compose runs on the host tick only when something changed (output, event, timer), coalesced to the existing `pacing`. Needs a PR-1 measurement of `render_workspace_with_cell_size` for a 200x60 viewport with 8 panes (budget: well under one frame at 60 Hz).

#### 2.3.2 As built in PR 3 (host side)

- Wiring: `attach::host::start_attach` passes the compose sink, so `compose` is on in the production host only. `AutomationControlPlane::host_tick` drains compose requests after attach requests and calls `compose_publish` before the per-pane publish. `@screen` is composed only while a client is attached to it (`ClientRegistry::screen_clients`), at the size owner's applied size (the plane viewport while only `ro` clients exist), and republished only when a cell, the size or the title changed (that is when the grid generation is bumped). Cost is one compose per 25 ms tick while an `@screen` client exists.
- Input: key/mouse events are converted by `input::client_event` and fed to `handle_wm_key_event` / `handle_wm_mouse_event` (viewport = the applied size); chunked `Paste` is reassembled per client (1 MiB cap, 10 s stale timeout, `PasteAbort` from the connection discards the rest of an over-limit paste) and delivered via `handle_wm_paste_event`. Focus is accepted and ignored (the in-process loop ignores it too); key release is dropped (as in-process); a `Quit` result never ends the host. Key events run with the attach-origin flag, like `Act`, so a client cannot `attach.kick`. The plane re-checks the `rw` role from the registry before applying anything.
- `ClientInfo` sets the `KeyEnv` used for that client's events; `cell_px`, color depth and graphics are stored by later PRs (9).
- Resize: a v2 `Resize` event goes through `SizeOwner::resize_event`: the owner resizes, any other `rw` client only has its size recorded and it applies when that client becomes owner by typing. v1 `Resize` is unchanged.
- `Env`: scoped by a thread-local guard (`pty::client_env`) around one client's event dispatch, applied by `inject_live_env` to panes spawned in that scope; names re-checked against the allowlist. Existing shells and panes spawned by RPC/timers/restore never see it.
- Test hook: `WindowManager::trace_actions` (cfg(test)) records every applied `Action` for the parity harness.

#### 2.3.5 As built in PR 6 (host lifecycle)

Already in place from PRs 3-5 (verified, not redone): flock-serialized `ensure_host` plus 3-client race test; `:quit` = detach (`Bye{client_quit}`, no signals, trap test); `:quit --end` ends the host; host spawned `OnCrash` in its own session with client auto-reconnect (up to 60 s while a supervisor can bring the host back); env allowlist applied to new panes only; client `oom_score_adj`; `HostTooOld` for proto < 2.

Added in PR 6:
- **Host log**: a supervised session host's stdout/stderr are piped to the supervisor and written to `<runtime>/logs/host-<name>.log` (`src/daemon/hostlog.rs`: `0700` dir and `0600`, `O_NOFOLLOW`, rotated at 4 MiB keeping `.1`..`.3`). The supervisor adds `supervisor: host started/exited` lines. The host initialises tracing to stderr with `RUST_LOG` (default `bilterm=info`). `bilterm daemon logs [NAME] [-n N] [-f]` (default `main`, 200 lines).
- **`ensure_host` hardening**: lock timeout names the lock file and the recovery command; the client re-ensures once when the host it found is gone while connecting (`daemon stop main` racing a launch); lock mutual-exclusion unit tests; 6-way simultaneous-launch e2e (one supervisor, one shell, one logged start).
- **Soft memory limit**: new hosts started by `ensure_host` get `--memory-soft 8G` (`BILTERM_HOST_MEMORY_SOFT=<size>|off`): systemd user scope `MemoryHigh` only (throttle; no `MemoryMax`, no OOM policy) where available, else an RSS warning in the host log. The hard limit stays off. Existing `--memory-max/--memory-high` semantics are unchanged.
- **Skew notice** (`src/thin/skew.rs`): a host of a different build than the client attaches normally and shows a 4-line bottom notice (25 s) naming the relation (older/newer/different), the versions and the options (`bilterm daemon restart --live`, `bilterm daemon stop main`, update the client). The client never restarts, stops or signals the host. Matrix tested: older, newer, equal (fake compose host) and protocol 1 (fake, refused).
- **Crash restart notice**: after a non-deliberate reconnect to a different host process the client also rings the bell (the notice text is PR 8's `host restarted - shells are fresh, scrollback restored`); a skew notice, if any, is appended.
- **`ctl`/`agent`/`pane`/... with no target** prefer a running `main` (found in the `bilterm daemon` runtime dir) over other instances and over the model-only `default` daemon; `BILTERM_SOCKET` and `--daemon-name` still win.
- Logout/reboot ends the host (no linger magic); `loginctl enable-linger` is documented only.
- Deferred: `bilterm --mcp` is a standalone in-process MCP server with its own model, not a client of a daemon, so there is nothing to redirect (an MCP stdio proxy to `main` is a separate feature). The N-1 binary skew test is replaced by fake hosts (protocol 1 and a compose-capable different version); a real N-1 build belongs to PR 12's handover CI.

#### 2.3.7 As built in PR 7 (keeper adoption into `main`)

Already present, reused: quit hand-off to `kept-<pid>` (`quit_handoff`), the pull protocol `auto_reattach::{discover_kept_hosts, adopt_from}` (newest first, `-2`/`-3` collision suffix, keeper retires, failures roll back), the host's accept socket (`with_transfer_listener`, `session.transfer`), stable alias files and per-process stable paths (`api::stable_socket`), `--in-process` hand-off, `--thin` ensure.

Added:
- **Adopt at host start**: `daemon::host_adopt::host_started` (called from the `--host-ptys` start in `main.rs` after config load and journal recovery, never on `--takeover`): for the host named `main`, unless `auto_reattach = false`, pulls every live keeper. The first keeper replaces the pristine startup session; after a journal restore (`pristine = false`) keepers are added beside the restored sessions. The note (`Reattached N terminal(s) ...`) is shown as the host status message.
- **Adopt into a running `main`**: `thin::ensure::ensure_host_named`, after the attach socket is up and still under the ensure lock, calls `host_adopt::adopt_into_running_host`, which sends `session.transfer {all, to:"main", takeover:false, retire:true}` to each live keeper (push into `host-main.xfer.sock`; the host tick receives it). Failures are logged and leave the keeper running; the lock serializes concurrent launchers. A receiver now renames (instead of refusing) a colliding session when the offer comes from a retiring sender (`validate_offer`: `offer.retire`), since a retiring keeper's sessions have nowhere else to go; a non-retiring `daemon transfer` still refuses collisions. Both adoption paths wait (at most 5 s) for each consumed keeper to exit, so a later adopter never asks a retiring keeper again (it would hand over its fresh empty session).
- **Stable socket, hosted**: `stable_socket::announce_hosted` makes the lineage a constant: new shells in any session host with a unix control socket get `<runtime>/stable/host-<name>.sock` (symlink to the control socket, valid across supervisor restarts because the target path is fixed); an adopted keeper's primary never replaces it, and its old paths (alias file plus `instances/<pid>.sock`) become aliases of it. The stateless `link_keeper_aliases` does the same for the running-host case.
- **Unchanged and verified**: `bilterm --in-process` quit hand-off; an in-process start while `main` runs is an independent classic workspace (it discovers only `kept-*`, so it never touches `main`; accepted default "share the view" applies to a second thin client).

Tests: real-binary e2e `tests/auto_reattach_host_e2e.rs` (isolated `XDG_RUNTIME_DIR`; in-process quit with a `trap` recorder and a background `sleep`, then `--thin`: same shell and sleep PIDs, `main` holds the PTY master (procfs `tty-index`), no signal, keeper retired, old `BILTERM_SOCKET` and the constant path answer; running `main` plus keeper: suffix `default-2`, in-process start leaves `main` alone). Unit: `stable_socket` hosted path and alias-file parsing.

Deferred: keepers that appear while `main` runs are only pulled on the next `--thin` launch (no background watcher); adopting does not yet notify attached clients beyond the status message; the stable symlinks are not removed when `main` ends (they dangle until the next host start).

#### 2.3.3 As built in PR 5 (thin TUI client)

- `src/thin/`: `ensure` (flock-serialized `ensure_started_exe_full(.., OnCrash, host_ptys, attach)` then wait for `host-main.attach.sock`), `translate` (crossterm to wire events, 8 KiB paste chunks, paced and coalescing `EventQueue`), `screen` (`@screen` snapshot/delta model, title), `blit` (ratatui diff paint, OSC 52, title), `session` (event loop, jittered reconnect up to 60 s while a supervisor can still bring the host back), `term` (`ClientInfo`, env allowlist, `oom_score_adj` 500 on Linux).
- Selection: `--thin`, or `ui_mode = "thin"` on a bare launch; `--in-process` wins. Unix only.
- Host additions: supervisor `--attach`; hosts spawn in their own session (`setsid`); compose queue 2048; `Bye{client_quit}` detaches the asking client after a quit (`:quit`, Ctrl-Q, Exit Guard choices); `:quit --end` sets `WindowManager::take_end_requested` and the host loop ends the host; bell and OSC 52 are forwarded as `Bell`/`ClipboardSet` to `@screen` clients.
- Old host (proto < 2 or no `compose`): `LinkError::HostTooOld`, exit 3. Host running without attach: exit 1 with a hint. No UI is ever started in-process as a fallback.
- Left for later PRs: skew prompt wired to `restart --live` (12, done: see 2.3.9). (Image sideband: PR 9, see 2.3.6.) (Host log file: PR 6, see 2.3.5; journal: PR 8, see 2.3.4.)

#### 2.3.4 As built in PR 8 (journal-backed crash recovery)

- Already present, reused: supervisor restart (`OnCrash`, backoff 1/2/4/8 s) and crash-loop breaker (5 in 120 s, `restart_policy`/`supervise`, unit-tested), `SavedWorkspaceSession` snapshot + `apply_saved_session_snapshot` (layout, cwd, titles, screen tails, fresh shells), `secure_fs` durable `0600` writes with `.bak` fallback, thin-client reconnect loop. The older `wm/journal.rs` `WorkspaceJournal` has no real layout tree (one fixed ratio) and no restore path, so the host journal wraps the session snapshot format instead.
- New: `src/wm/host_journal.rs` (`HostJournalStore`: `recover`, `flush_if_due`, `discard`; bounds on write and again on read). The host loop flushes every 3 s when the snapshot changed (`api/host_tick.rs`); `main.rs` recovers before the plane starts (never on `--takeover`); `host_shutdown` (`:quit --end`, SIGTERM, hand-off) discards the journal, so a leftover journal means the host died. A `.restoring` marker stops a journal that crashes the restore from being retried.
- Client: reconnecting to a different host pid after an unannounced loss shows `host restarted - shells are fresh, scrollback restored` for 20 s; a `failed` supervisor record makes the client exit with a loud crash-loop message instead of "no longer running".
- Deferred: only the active session is journalled (other sessions of the host restore as layout profiles only when saved); the screen tail is the visible rows, not deep scrollback; no wire-level restart notice (client infers it from the changed host pid); active-window focus is not restored.

### 2.4 Where Actions run

Always on the host via `WindowManager::apply(Action)` (ARCH single entry point stays true; `attach_origin` already marks client-origin actions, and kick stays refused from them). Clients never interpret keybindings. This also removes the need to mirror the key profile logic in the client.

### 2.5 API / MCP / RPC, Artifact Studio, HUD, recording

- API/MCP/HTTP/WS sockets are bound by the host only, at stable paths (`stable_socket` already gives shells a stable alias; in thin mode the target is simply the host and never changes, so the alias machinery degenerates to a constant). `bilterm ctl` with no target must prefer the running `main` host over the `default` model-only daemon it auto-starts today (open question 6).
#### 2.3.6 As built in PR 9 (image/clipboard sideband)

Already present, reused: OSC 52 writes (pane -> host `ClipboardSet` -> client terminal, payload re-validated on the client); OSC 52 reads refused end to end (the VT never forwards `?`; `ClipboardReply` stays unused, as in-process); the VT's Kitty/Sixel decoder with its caps (512 px, 64 placements, 16 MiB per terminal) and half-block cell rendering (so every client already saw images as cells); the in-process opt-in true-pixel path (`tui_media_gfx`, `BILTERM_BROWSER_GFX`) and its overlay rule; the image paste store (`clipboard_image`: sniff, dimension caps, `0600` LRU store, orphan sweep).

Added:
- Capabilities `surfaces` and `image_upload` (`src/attach/sideband.rs`), granted only with `compose` at proto 2 when the client lists them. New v2-stamped types: host `Surfaces` (`0x8f`) `{screen_cols, screen_rows, items:[{id, rev, col, row, cols, rows, px_w, px_h, data_b64?}]}` (the complete placement list; `data_b64` RGBA only when the client does not hold `(id, rev)`), client `ImageChunk` (`0x0d`) `{id, seq, total (seq 0), last, data_b64}`.
- Host: `HostView::compose_with_surfaces` collects, in the same compose pass, VT graphics placements (ids `0x4000_0000 | pane << 16 | placement`) and visible browser/video canvases (`tui_media_gfx::begin_collect`; cells keep their half-block rendering, so non-pixel clients and dropped surfaces degrade to cells). Nothing while `has_blocking_overlay` (modal, drawer, floating panel, stacked layout); placements the pane clips are left to cells. `SurfaceTracker` rebuilds pixels only when a source changes, downscales media to the 1 MiB cap, and limits a media surface to one change per 100 ms. `Published.surfaces` is computed only while an `@screen` client offered `surfaces`.
- Per-client `SurfaceSync` (in `ConnStream`): pixels sent once per `(id, rev)`, moves/removals as metadata only, 16 items and 2 MiB of pixels per frame, 8 MiB/s (burst 4 MiB) per client, reset after a lag drop. Worst-case frame is about 2.8 MB, under the 4 MiB cap.
- Client (`src/thin/surfaces.rs`): with `BILTERM_BROWSER_GFX=kitty|auto` (Hello offers `surfaces`, `ClientInfo.graphics = ["kitty"]`) validates each frame (geometry inside the screen, exact RGBA length, counts, unique ids; a bad frame is ignored with one notice), caches only listed ids, paints the difference with Kitty `a=T` (tmux passthrough wrapped), deletes moved/removed ones (`a=d,d=i`), hides all while a notice is up or when a surface does not fit the terminal, repaints after a resize, deletes everything on exit. Sixel/iTerm2 output on the client terminal is not implemented (those terminals keep the cells).
- Image paste (`src/thin/imgup.rs`): a plain `Ctrl+V` press is held back while the client probes its own clipboard off-thread (later keys are queued behind it in order); an image is read with the same bounded shell-out (`ShellImageSource`, cap `[clipboard.images] max_image_mib`), else the key goes to the host unchanged. Upload: 32 KiB chunks, one per 25 ms tick; any host error stops it. Host (`UploadState` per connection): `rw` only; declared `total` checked against the configured per-image cap (ceiling 64 MiB) before buffering, reserved from a shared 32 MiB-default upload budget (`MemBudget`, separate from the local-read budget), strict sequential chunks, length must match, stale after 30 s, 4 MiB/s bucket; the finished image goes to the plane as `ComposeRequest::Image` and `WindowManager::paste_uploaded_image` stores it (`store_bytes`: sniff, dimension caps, `0600`, LRU 256 MiB) and pastes the quoted path into the focused pane with the same status line and clipboard record as `:paste image`. Requires `delivery = "path"`.
- Tests: `attach::sideband_tests` (round trips, v1-header rejection, oversize/malformed chunks and surfaces, diff/budget/rate, tracker, upload assembly and budget), `attach::sideband_route_tests` (capability matrix, kitty placement to pixel clients only, late joiner, overlay hide/return, upload refusals and plane routing), `thin::surfaces`/`thin::imgup` unit tests, `wm::host_surfaces` downscale, and real-binary e2e in `tests/thin_client_e2e.rs` (kitty sample painted only with the opt-in and deleted on exit, `Ctrl+V` upload through a fake `xclip` stored `0600` byte-identical and pasted as a path, 11 MiB clipboard image refused on the client, OSC 52 write reaching the client terminal and reads never forwarded).
- Deferred: `:paste image` / leader chord / RPC image paste from a thin client still read the host clipboard (a host-to-client image request message would route them to the client); `delivery = "passthrough"` cannot apply to uploads; sixel or iTerm2 output on the client terminal; pixel-accurate occlusion under floating windows (any overlay hides all pixels instead); GUI client consumption of `Surfaces` (PR 11).

#### 2.3.7a As built: clickable URLs on the client (`URL-01`)

- Capability `open_url` (`src/attach/sideband.rs`, offered by `bilterm --thin`) and `ClientInfo.browsers` (ids of the client's detected browsers, at most 16 `[a-z0-9-]` tokens, omitted when empty). New v2-stamped host type `OpenUrl` (`0x90`) `{url, browser?}`.
- Host (`src/api/host_compose.rs`): while it applies a client's `Event`, the WM's URL target is `Client { browsers, can_open }` (`src/wm/url_open.rs`), so a click, menu pick or `:open-url` from that input queues the request instead of launching on the host; after the event the queue goes to that client only. Without `open_url` the user gets a status message and nothing opens.
- Client (`src/thin/session.rs`): re-validates the URL (`url_open::validate_open_url`), resolves the browser id against its own detection table only, and honours `OpenUrl` only within 10 s of a local button press/release or key press.

#### 2.3.8 As built: remote attach proxy (`src/attach/proxy.rs`)

`bilterm attach-proxy [--host NAME] [--no-start]` (dispatched in `main()` before the tokio runtime and any logging) resolves the runtime dir, then either `thin::ensure::ensure_host_named(NAME)` or, with `--no-start`, requires an existing safe `host-<NAME>.attach.sock` (else exit 1, `EXIT_IO`). It connects, checks the peer uid, and relays with two blocking copy threads: stdin -> socket (on stdin EOF: `shutdown(Write)`), socket -> stdout (flush per chunk). Exit 0 on socket EOF, or on stdin EOF followed by socket EOF (bounded 10 s drain); 1 on connect/IO errors; 2 on bad arguments. stdout carries only socket bytes; diagnostics go to stderr; no TTY needed; nothing is ever signalled. The client side (`--thin --remote DEST` runs `ssh -T -- DEST bilterm attach-proxy`; `--thin --socket PATH`) treats the proxy's stdio as the attach stream. Tests: `tests/attach_proxy_e2e.rs` (v2 handshake and a screen frame through the proxy, clean exit, host still alive; `--no-start` with no host; bad name).

- `api/live.rs` (UI binds `instances/<pid>.sock`) is retained only for in-process mode.
- Artifact Studio loopback server and Mission Control HUD, agents watchdog, traffic bus, agent mail are WM state: they run in the host with no change and keep running with zero clients, which is strictly better than today (watchdog and HUD feed no longer stop when the UI exits). The HUD is rendered into the composed frame like any window.
- Recording: per-pane `.cast` is pane state. Whole-workspace recording composites at the last owner viewport, or a default size if none has ever attached.

### 2.6 Clipboard and image paste

OSC 52 writes: host sends `ClipboardSet`; the client writes to its terminal/OS clipboard (existing message). Reads: `ClipboardReply` already exists for the reverse. Image paste: the client reads the system clipboard image (it has `DISPLAY`/Wayland/macOS pasteboard; the background host usually does not), enforces the owner-chosen limits (10/32/256 MiB), and uploads bytes in bounded chunks; the host stores privately (`clipboard_image`) and pastes the path, preserving "path paste, shell-out, no persist". Only when host and client share a desktop environment may the host shell out itself; default is client-side capture.

#### 2.3.9 As built in PR 12 (live host upgrade UX)

Already present, reused: `daemon restart --live` (`restart_live`: `--takeover` host, `session.transfer {all, takeover, retire}`, stage/commit/rollback with `ReleasedPty::reclaim`), the skew notice (`src/thin/skew.rs`), the deliberate-shutdown reconnect (`Bye{host_shutdown}`), the ensure lock.

Added:
- **Prompt** (`src/thin/upgrade.rs`, wired in `src/thin/session.rs` `Up`): a local host that is older or a different build (`upgradeable`; never a newer host, never `--remote`/`--socket`) gets the skew notice with a question. `y` arms it (held back, notice says `press Enter`), `Enter` accepts; `Esc` declines silently; any other key or paste declines and goes to the host as usual (with the held `y`), so typing blind (`yarn ...`) never upgrades; an unanswered prompt (25 s) is a no. One question per client lifetime. Mouse/resize/focus pass through. Owner decision (confirmed after PR 12): the confirm stays two keys, `y` then `Enter`; no single-key accept.
- **`--upgrade-host`** (implies `--thin`): accept without asking; with a host too old for the thin client (`HostTooOld`) it upgrades first, then attaches. Refused (exit 2) with `--remote`/`--socket`. Not `--yes`: a bare `--yes` on the TUI launch would read as a general confirm; the flag names what it does.
- **Hand-over**: `upgrade::run_blocking` = `restart_live(None, runtime, "main")` with the client's binary, under the ensure lock (no launcher can start a competing host between the old host leaving and the new one taking the daemon lock), on a blocking task. The client keeps painting; the old host's `Bye{host_shutdown}` starts a reconnect with a 60 s window; the result notice (`upgraded live to vX: pid A -> B, N terminal(s) kept their shells` or `host upgrade failed and was rolled back ...` plus bell) comes when the task ends.
- **Supervised takeover**: when the old host has a live supervisor, `restart_live` starts `bilterm supervisor --takeover` (same restart mode and limits; soft limit from `BILTERM_HOST_MEMORY_SOFT`) instead of a bare daemon; it prints `host-pid N` once so a rollback can kill the supervisor first and then the host. `TakeoverGate`: until the takeover host holds the daemon lock the new supervisor publishes no record and treats any exit as final (a failed hand-over never starts a competing empty host); after the commit it publishes and re-asserts its record for 3 s, and `publish` never lets a supervisor's final record overwrite a different live supervisor's running record (the old supervisor, possibly an older binary, exits right then).
- **Test seams (debug builds only)**: `BILTERM_FAKE_HOST_VERSION` makes a host advertise another version (never passed to a takeover host); `BILTERM_FAULT_TAKEOVER_COMMIT=1` makes a `--takeover` receiver answer `Failed` after `Commit`.

Tests: `tests/thin_live_upgrade_e2e.rs` (real binary on a pty): accept (`y`, `Enter`; same shell PIDs, client reconnected, new host advertises this build, fresh supervisor owns it and restarts it after `kill -9`), commit fault (old host, pane PIDs and supervisor record unchanged, no takeover process left, client keeps typing), decline (`y` then another key), `--upgrade-host`, remote refusal; unit tests for the prompt state machine and notices. N-1 -> N: the in-suite "older host" is this binary with a faked version, because building a real previous release costs a second full compile per run; `scripts/handover-n1.sh [TAG]` builds the tag (default: newest `vX.Y.Z` release tag older than HEAD; `scripts/ci-local.sh` runs it as stage `n1`) and runs `a_real_previous_release_host_hands_over_to_this_build` (old binary's own `--thin` starts `main`, this build attaches with `--upgrade-host`); skipped when `BILTERM_N1_EXE` is unset.

Deferred: the GUI dialog (PR 11's GUI client); Windows (no live transfer); macOS is untested here; hosts older than 3.4 have no `session.transfer` and only get the notice.

### 2.7 Security

Unix: socket `0600` in a `0700` dir (`secure_fs`), kernel peer-UID check already implemented for Linux and macOS (`src/attach/listener.rs`); no token needed. Event/Env/chunk messages are size-capped and rate-limited (existing token bucket). `ro` clients cannot send events. Same-uid is the trust boundary, as for the JSON-RPC socket. Loopback TCP (remote attach, optional) requires the bearer token file (0600) as the HTTP path does now. Env propagation is allowlisted by name. Logs never contain event payloads (passwords typed into panes).

### 2.8 Windows

Thin client is the real Windows answer: the host owns ConPTY for the child's whole life, so no handle hand-off (which the spike could not verify) is needed for UI crash survival. Transport: per-user named pipe `\\.\pipe\bilterm-<user>-main` with an ACL restricted to the current user (tokio `named_pipe`), peer SID check. Host spawned with `DETACHED_PROCESS | CREATE_BREAKAWAY_FROM_JOB` so closing the console or a parent job does not kill it. Host upgrade stays snapshot-only (shells restart) as in the parent plan; parked. The attach listener is `cfg(unix)` today and gains a named-pipe transport as a separate PR; not on the Linux/macOS critical path.

## 3. Host lifecycle

- Auto-start: `bilterm` (TUI or GUI) calls `ensure_host("main")`: take the daemon lock (`supervisor::acquire_lock`), else connect. The existing `ensure_started_opts(.., OnCrash, .., host_ptys=true)` plus `--attach` is the spawn path. Race-safe by the lock; the loser connects. First launch with a legacy kept host present adopts it (`--takeover`/transfer), so users upgrading in place lose nothing.
- Quit: `:quit` and window close = detach (client exits, host untouched, no signals). `:quit --end` (`Action::QuitEnd`) and `bilterm daemon stop main` end the host and all terminals (explicit, confirmed). No hand-off is attempted in thin mode.
- Crash recovery: supervisor restarts the host (`OnCrash`, breaker 5 per 120 s). The journal (`wm/journal.rs`) is written periodically and on structural change; a restarted host restores layout, cwd and scrollback tails with fresh shells and says so loudly on the next attach. Surviving a host crash with live shells is a non-goal (needs a PTY-holder, option E, as a possible later hardening). Clients reconnect with jittered backoff, show "host restarting" instead of exiting.
- Version skew: client reads `HelloOk.host_version/proto`.
  - Same proto: proceed.
  - New client, old host (proto too old for `compose`): offer (TUI prompt / GUI dialog / `--yes`) `daemon restart --live` to a new-binary host: stage/commit/rollback hand-over, same PIDs, clients reconnect. The spike's constraints apply: reader quiesced before send, fd copies held until ACK (macOS), child exit status becomes "unknown" for adopted children. If the old host cannot transfer (pre-3.5), fall back to proto-1 pane viewer with a banner; never fall back to starting a competing in-process UI that would also spawn shells.
  - Old client, new host: host serves the highest common version; proto-1 attach keeps working.
  - The host must always be able to `session.transfer` to a newer binary: this is the contract that makes upgrades non-destructive, and a CI test (N-1 binary host handing to N) guards it.
- Reaping: supervisor reaps host; host reaps panes via `child_watch`. Stale lock/socket cleanup via `liveness.rs`. Clients that vanish are expired by idle timeout (exists).
- Logging: host stdout/stderr to `<runtime>/logs/host-main.log` (0600, size-rotated), `RUST_LOG` honored; `bilterm daemon logs main`. Client logs stay in `bilterm.log`.
- Resource guards: scrollback governor budget is per host (all panes share it, so budgeting matters more than today); supervisor memory limits default on for the host at a generous value (open question 9).

## 4. Migration plan (each PR small, green, backward compatible)

The in-process UI and the quit hand-off remain the default and fully working until PR 10. Everything before that is additive and opt-in. PR 10 has landed: a bare launch on Unix is now the thin client; `--in-process` / `ui_mode = "in-process"` keep the in-process UI (retained two releases), and Windows stays in-process by default.

| # | PR | Content | Tests | Effort |
|---|---|---|---|---|
| 1 | Host compositor (DONE: `src/wm/host_compose.rs`, `tests/host_compose_parity.rs`; ~0.3 ms release / ~13 ms debug per 200x60x8-pane frame; hardware cursor is `None` because the TUI paints a software caret into cells; true-pixel media placements are PR 9) | `HostView::compose(cols,rows) -> ComposedFrame` (cells, cursor, title) reusing `ui::renderer` on a headless host WM; fix any renderer reads of GUI-only/in-process-only state; measure cost | Headless: insta snapshot parity between direct render and `compose` for 6 scenarios (tiled, floating, modal, drawer, HUD, zoom); perf budget test | M (3-4 d) |
| 2 | Protocol v2 core | Version bump, `compose` cap, `@screen` virtual pane on `WireGrid`/diff, `Event`, `ClientInfo`, `Env` messages with limits; v1 clients unchanged | Frame/msg golden tests, fuzz decode, version-negotiation matrix (v1/v2 x v1/v2), lag/resync, rate-limit | M (3 d) |
| 3 | Host input routing (DONE: `src/api/host_compose.rs`, `src/input/client_event.rs`, `src/attach/screen_grid.rs`, `src/pty/client_env.rs`, tests `src/attach/input_route_tests.rs`; see 2.3.2) | Feed `Event` into the real key/mouse/paste paths with per-client `KeyEnv`; rw/ro enforcement; resize owner | Parity harness: run one scripted event stream in-process vs over a loopback conn, assert identical frames and Actions; ro rejection; size-owner races | M (3-4 d) |
| 4 | Host feature-parity audit and fixes | Matrix of UI-mode features vs `host_ptys` host: HTTP/WS/SSE, Artifact Studio, editor, speech/STT, media canvases, recording, tmux/ssh fleet, clipboard registry, agents HUD, config reload, drawer. Fix gaps or gate them explicitly | Per-feature headless tests against a host WM; checklist in the PR | L (5-8 d), splittable per feature |
| 5 | Thin TUI client (DONE: `src/thin/`, `tests/thin_client_e2e.rs`; see 2.3.3) (opt-in `--thin` / `ui_mode = "thin"`) | `ensure_host` + connect + blit composed frames + forward events + env + reconnect; raw-mode setup/restore; `oom_score_adj` raise; client-side clipboard/OSC 52/title/bell | Real-binary PTY e2e (pattern of `tests/auto_reattach_e2e.rs`, `attach_a7.rs`): start, type, `kill -9` client, relaunch, same child PIDs and screen; terminal close; reconnect during host restart | L (5 d) |
| 6 | Host lifecycle (DONE: see 2.3.5) | `ensure_host` race-safety, log file + `daemon logs`, `:quit` = detach semantics, `:quit --end`, `daemon stop main`, version-skew prompt wiring, `ctl` prefers `main` | Concurrent-launch race test, stop/end tests, skew matrix with N-1 binary | M (3-4 d) |
| 7 | Keeper adoption into `main` + stable socket (DONE: `src/daemon/host_adopt.rs`, `tests/auto_reattach_host_e2e.rs`; see 2.3.7) | `main` host adopts `kept-*` on first start (transfer exists); stable alias degenerates to constant when hosted | Extend `tests/auto_reattach*.rs` | S (2 d) |
| 8 | Journal-backed crash recovery (DONE) | Periodic journal flush in host, restore on supervised restart, client "host restarted" notice | Kill host mid-session: layout/cwd/scrollback restored, shells fresh; breaker test | M (3 d) |
| 9 | Image/clipboard sideband (DONE: `src/attach/sideband.rs`, `src/wm/host_surfaces.rs`, `src/thin/{surfaces,imgup}.rs`; see 2.3.6) | `Surfaces` frames for sixel/kitty/media, client-side image paste upload | Round-trip tests, size-cap tests, e2e with kitty-graphics sample | M (4 d) |
| 10 | Flip TUI default to thin (DONE: `src/thin/mod.rs` `DEFAULT_UI` / `choose_with_default`, config `ui_mode` default empty = platform default; Unix bare launch -> thin, Windows -> in-process; unit matrix in `src/thin/mod.rs`, e2e `tests/thin_client_e2e.rs` `bare_launch_is_the_thin_client_by_default`); `--in-process` escape hatch retained two releases | Config/default change, docs, CHANGELOG | Full `scripts/verify.sh`, e2e matrix Linux + macOS | S (1-2 d) + soak |
| 11 | GUI client spike then port (SPIKE DONE, PR #252: [`gui-thin-client-spike.md`](gui-thin-client-spike.md); decisions accepted; port in progress: 11a `GuiFontPrefs` (DONE, #255), 11b GUI session core `src/thin/session_core.rs` + `src/thin/gui/` (DONE, #258), 11c host compose per surface kind (DONE: `src/api/host_compose.rs`, `src/attach/hub.rs` `ScreenSet`, tests `src/attach/surface_route_tests.rs`), 11d pixel sidebands (DONE: `gui_pixels`, `GuiLayer`, `FontNotice`, `SurfaceLimits::GUI`), 11e Linux/X11 window (DONE, `tests/thin_gui_x11_e2e.rs`), 11f macOS window (DONE, manual QA pending), 11g docs + opt-in config `gui_ui_mode` (DONE except the default flip: user guide chapter 19; `thin::choose_gui_with_default`, `DEFAULT_GUI_UI` still in-process; the flip waits for the soak and owner approval)) | Hybrid on option A: composed cells + `Surfaces` + small pixel sidebands. Port: 11a `GuiFontPrefs` (canvases take client font prefs, not `&WindowManager`); 11b GUI session core (reconnect, notices, clipboard, image paste, `OpenUrl`); 11c host compose per surface kind; 11d pixel sidebands (canvas/Tektronix/agents surfaces at client cell px, overlay rects, smooth-scroll offsets); 11e Linux/X11 window productionized (`--thin-gui` opt-in, client-local font zoom); 11f macOS CoreText window; 11g docs + opt-in soak, then GUI default flip (`--in-process` kept two releases); Windows after the named-pipe transport | Headless frame tests (`thin::gui_paint_tests`); Xvfb e2e; manual GUI QA on Linux/macOS | L (spike 3 d; port about 21-27 d for Linux + macOS) |
| 12 | Live host upgrade UX (DONE: `src/thin/upgrade.rs`, `src/thin/session.rs` `Up`, `src/daemon/restart_live.rs` supervised takeover, `src/daemon/supervise.rs` `TakeoverGate`, `tests/thin_live_upgrade_e2e.rs`, `scripts/handover-n1.sh`; see 2.3.9) | Wire skew prompt to `daemon restart --live`; N-1 to N CI test | Handover e2e, rollback fault injection | M (3 d) |
| later | Per-client view state (own active session/focus), Windows named-pipe transport, extra named hosts | | | out of scope here |

Ordering and parallelism:
- Serial spine: 1 -> 3 -> 5 -> 10 -> 11. PR 2 must land before 3 and 5 but is parallel to 1.
- Parallel from the start (independent subagents, disjoint files): PR 1 (`wm/`, `ui/`) with PR 2 (`attach/`); PR 4 (audit, split per feature) in parallel with both; PR 6 (`daemon/`) and PR 8 (`wm/journal.rs`) after PR 2 in parallel with 3.
- After 5: PR 7, 9, 12 parallel.
- Per repo rules: one `scripts/verify.sh` at a time (nvme write cliff), `CARGO_BUILD_JOBS=4`; subagents share no files across parallel PRs, `src/**/*.rs` stay under ~800-1000 lines (new modules, not growth of `wm/mod.rs`), `handle_wm_key_event` stays <= 80 lines.

Total: about 6-8 engineer-weeks to a default-on TUI (PRs 1-10), plus 2-3 weeks for GUI.

## 5. Options and recommendation

Options (end-state): (1) keep pull-style hand-off only (today; fails on crash), (2) per-pane PTY holders (option E; shells survive, everything else stops), (3) host-per-session thin clients (best isolation, breaks cross-session features), (4) one supervised per-user host, composed-screen thin clients, GUI via sideband (chosen), (5) replicated model/client-side VT (rejected, section 2.3).

**Recommendation**
1. One supervised, setsid-detached host per user (`main`), owning PTYs, VT, scrollback, the whole `WindowManager`, API/MCP/HTTP, Studio, HUD, recording; clients never own any of it.
2. Extend the existing attach protocol to v2 with a composed-screen mode and event forwarding; the host runs the same renderer and input code, so in-process and thin cannot drift.
3. Ship in 12 additive PRs; TUI first (opt-in, then default), GUI after a fidelity spike; the quit hand-off stays for in-process mode and as the migration bridge.
4. Host crash restores layout/scrollback from the journal with fresh shells; host upgrades use the existing live transfer with the N-1 test as a guard.
5. The client raises its own `oom_score_adj` and never spawns shells when a host exists; Windows follows via named pipes without any handle hand-off.

Risks: composed-screen fidelity for graphics/media (PR 9, GUI spike); renderer code that reaches into UI-process-only state (PR 1); feature gaps in the host-mode WM (PR 4, largest unknown); behavior change for users who run two bilterm windows today (question 2); one-process blast radius (a runaway pane can OOM the host: scrollback governor plus supervisor limits, per-session hosts remain possible); macOS hand-over quirks (spike 1e); "unknown" exit status for adopted children.

Parked, dependencies/out of scope: per-window tolerant transfer (#211 item 2), Windows ConPTY hand-off, `:detach`, #93 multi-keeper recheck (thin mode makes the outgoing-session-kill question a host-internal model question, still to be re-verified: `switch_or_create_session` path 2 drops live panes when switching to a saved-only layout; host mode inherits that bug unless fixed first, so #93 is a precondition for PR 10).

## 6. Open questions for the owner (recommended default in brackets)

1. Single per-user host vs host per session? [Single host `main`; protocol allows more later.]
2. A second `bilterm` launched while one is attached: share the same view (tmux attach) or get an independent workspace as today? [Share the view in v1 with a status hint; `-n` makes a new session; independent per-client views as a later phase.]
3. Rollout: opt-in for one release, TUI default after soak, in-process fallback `--in-process` kept for two releases? [Yes.]
4. GUI: composed cell stream plus sideband surfaces (cell fidelity, faster) or a richer layout/model protocol (native chrome, slower)? **CLOSED (owner accepted, PR #252):** hybrid on option A: cell stream plus `Surfaces` plus small pixel sidebands. Per-pane/per-panel font scale dropped for v1; compose once per surface kind; font zoom client-local; Linux, then macOS, then Windows (after named pipes); GUI default flips only after an opt-in soak, `--in-process` kept two releases. See [`gui-thin-client-spike.md`](gui-thin-client-spike.md) section 7.
5. Host crash: auto-restart and restore layout with fresh shells, or stay down and ask? [Auto-restart with a loud notice.]
6. Should `bilterm ctl`/MCP with no target prefer `main` over the model-only `default` daemon? [Yes, and the model-only default stays only as fallback.]
7. Host name and location: `main` in the existing runtime dir; log at `<runtime>/logs/host-main.log`. [Accept.]
8. Environment propagation to new panes: allowlist (DISPLAY, WAYLAND_DISPLAY, SSH_AUTH_SOCK, TERM_PROGRAM, COLORTERM, XDG_*)? [Yes, allowlist, new panes only.]
9. Default host memory limit via supervisor (soft/hard)? [Soft limit on, generous (e.g. 8 GiB high), hard off.]
10. `:quit` always detaches; ending everything requires `:quit --end` / `daemon stop main` with confirmation? [Yes.]
11. On logout/reboot the host ends (no linger magic). Document `loginctl enable-linger` only? [Document only.]
12. Windows named-pipe transport after Linux/macOS default flip, not blocking it? [Yes.]
13. Fix #93 (switch to saved-only session drops live panes) before PR 10? [Yes, as a precondition.]
