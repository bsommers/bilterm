# Research: drag and drop a window into another session in the drawer

Status: RESEARCH. DW1 DONE (see "As built"); DW2 and DW3 not started. Date: 2026-12-05.
Question (owner, verbatim): "research how hard it would be to drag and drop window into another session in the drawer ?"

Legend: S = one PR, under ~400 changed lines, no new protocol. M = 2-3 PRs, touches shared files or adds a new row
kind. L = new wire protocol or cross-process ownership change, several PRs, platform caveats.

## 1. Verdict

**Same host (one `WindowManager`, which covers the in-process UI and the thin client of the default host): it already
works.** Dragging a window row onto another session row in the drawer, or dragging a tiled window's title-bar grip onto a
drawer row, lowers to `WindowManageOp::Move` and moves the live window (PTY, scrollback, prompt) into that session.
The remaining gaps are small (S): you can only drag windows of the *active* session, there is no drop feedback for
non-pane windows (quick terminal, browser window, tray items), and the gesture is not documented in the user guide.

**Across hosts (a different session-host process): not possible today, and L.** The only cross-process mechanism moves
whole sessions by passing PTY master fds over `SCM_RIGHTS` (unix only). A per-window cross-host move needs a new
per-pane offer, pane-id remapping, a drawer row kind for remote hosts, and has no live path on Windows (ConPTY handles
cannot be passed). Because the product direction is one host per user holding every session
(`docs/plans/thin-client-ui.md:75`), the value is limited to legacy `kept-*` or extra named hosts. Recommended: do the S
polish (DW1, DW2), defer cross-host (DW3) until a second host per user is a real workflow.

## 2. What exists

### 2.1 Drawer row drag

- `src/wm/drawer/drag.rs` (126 lines). Only `DrawerRowKind::Pane(_)` and `DrawerRowKind::SessionHeader(_)` rows can
  be dragged (`drawer_drag_begin`, drag.rs:35-38). `LayoutGroup`, `QuickTerminal` and `FleetNode` rows cannot
  (`DrawerRowKind` is defined at `src/wm/drawer.rs:160-166`).
- Any row is a drop target; `session_of_row` walks back to the nearest session header (drag.rs:21-26).
- `drawer_drop_action` (drag.rs:65-105) produces:
  - window dropped on another session: `Action::WindowManage(WindowManageOp::Move { window_id, target_session,
    switch: false })` (drag.rs:73-77);
  - window dropped on a window of the same session: `WindowManageOp::Reorder { to }`;
  - session header dropped: `SessionManageOp::MoveOrder { name, target_pos }`.
- `drawer_drag_drop` (drag.rs:109-121) runs the action through `WindowManager::apply` and keeps the selection on the
  moved row. `Esc` lowers to `DrawerNavOp::DragCancel` (`:drawer drag-cancel`).
- Mouse path: `src/input/drawer_drag.rs:13-40` (`handle_drawer_row_drag`: down = begin, drag = update, up = drop),
  called from `src/input/mouse_wm.rs:729`; the `Esc` cancel is at `src/input/mod.rs:748`. The GUI feeds the same mouse
  events, so TUI and GUI share the path.
- Tests: `src/wm/drawer/drag_tests.rs` (reorder at :23, cancel and release outside at :55, session reorder plus
  cross-session `Move` at :79-116).

### 2.2 Window grip drag

- `src/wm/window_drag.rs` (218 lines), `window_drag_place.rs` (87), `window_drag_tests.rs` (180). A drag starts on a
  tiled window's title-bar grip. `DropZoneKind` (window_drag.rs:19-26) is `Place { target, how }` (swap, split
  left/right/top/bottom), `Drawer(row)` (move to that row's session) or `Float` (switch to Stacked).
- `zone_at` (window_drag.rs:138-152) accepts a drawer row whenever `drawer_drop_action(Pane(source), row)` is `Some`, so
  the window grip and the drawer row drag share one rule. `window_drag_drop` (195-212) lowers to
  `WindowManageOp::Place` or the drawer `Move`. Overlay: `src/ui/drag_zones.rs`. Mouse hooks:
  `src/input/mouse_wm.rs:473` (update) and `:677` (drop).
- `Place` is also `:window place`, RPC `window.place` and MCP `bilterm_window_manage`.

### 2.3 The move itself

- `WindowManageOp::Move` (`src/wm/window_manage.rs:25-29`, handler 341-352, `move_window_to_session` from 427).
  Requires the window to be in the active session (window_manage.rs:449-451); hydrates a saved-only target into a live
  parked session *before* touching the source (454-456), so a failure leaves the source intact; captures a single-step
  undo snapshot.
- Reached from colon `:window move` (`src/colon_command/parse_window.rs:104-116`), RPC `window.move`
  (`src/api/rpc_window.rs:28`), MCP `bilterm_window_manage`, the rename dialog, the navigator context menu
  ("Move to session...") and both drags. So the drag already satisfies UNI-R01 by sharing the `Action`.
- Bulk: `WindowBulkOp::Move { target_session }`. There is no tmux-style join-pane/break-pane; `Place` covers the
  swap/split part within a session.

### 2.4 Sessions and hosts

- All sessions shown in the drawer live in one `WindowManager`: the active session (`config.history_session` plus the
  live panes), parked live sessions (`window_manage.background_sessions`), and saved-only TOML sessions
  (`list_sessions()`). Rows come from `navigator_drawer_rows` / `classic_drawer_rows`
  (`src/wm/drawer/navigator.rs:180-210`). Live window rows appear only under the active session (navigator.rs:186).
- `FleetNode` rows (`src/wm/drawer.rs:612-672`) are SSH/tmux/host-profile nodes, not bilterm session hosts. No drawer
  code lists other bilterm hosts.
- The thin client (`src/thin/mod.rs:1-18`) attaches to exactly one host and paints that host's composed screen,
  including the drawer, which is drawn host-side. Several attach clients can share one host
  (`docs/plans/session-host-p2-attach.md:38`), but no client sees two hosts at once.

### 2.5 Cross-process transfer

- `src/wm/session_transfer.rs` (322 lines) + `src/daemon/transfer/{mod.rs,wire.rs}` + `src/pty/{handover.rs,fdpass.rs}`.
  Unit: whole live sessions. `stage_transfer(names)` releases every PTY of the named sessions (session_transfer.rs:88),
  `commit_transfer` drops them (153), `rollback_transfer` reclaims them (184); the receiver's `install_transfer` (256)
  adopts them under the same session names *and the same pane ids*. Name collisions are refused unless
  takeover/retire (validate_offer, 212-253).
- Wire: AF_UNIX `SCM_RIGHTS` (`src/pty/fdpass.rs`), magic `BTXF` v1 20-byte header (`wire.rs`), sockets
  `host-<name>.xfer.sock` / `.takeover.sock` (0600, peer uid checked). Child pids are unchanged, VT replay is preserved,
  the old host lives until commit. Limits: 256 sessions, 1024 panes, offer <= 256 MiB.
- Surfaces: `DaemonSupervisorOp::SessionTransfer` (`src/action.rs:468-475`), `:daemon transfer ... --to <daemon>`,
  RPC `session.transfer` (`src/api/rpc_daemon.rs:199-213`), MCP `bilterm_daemon`, CLI.
- Windows: `src/pty/mod.rs:490` (handover is unix-only); "ConPTY handles cannot be passed between processes"
  (`auto_reattach.rs:229`, `execute_daemon_transfer.rs:86-87`). `docs/plans/session-host-architecture.md:119` lists a
  `DuplicateHandle` route as UNVERIFIED; the fallback is snapshot-only (shells lost).
- `docs/plans/drawer-session-model.md:39-45` planned "drawer drag onto a daemon row" (H1) using per-session
  `session.transfer`; not implemented. Its status line ("Nothing below is implemented", line 3) is stale: M4 (drag,
  reorder, move) is implemented.

## 3. What is missing

| Gap | Size | Notes |
|---|---|---|
| Drag a window that is in a parked (background) session | S-M | Rows for parked live sessions show no window rows (navigator.rs:186), and `Move` refuses a non-active source (window_manage.rs:449). Needs `Move { from_session }` or an internal activate-move-restore, plus window rows for parked sessions (unfold). |
| Drag the quick terminal / browser window / tray item into a session | S | `QuickTerminal` rows are not draggable. After milestones 2-4 land, a browser window is a pane-like window (it can move); the quick terminal is per session by design and should *not* move (it is the session's own scratch shell; refuse with a reason). Tray items restore-then-move. |
| Drop feedback | S | The drawer row under the pointer is highlighted, but the target session gets no "will move here" chip; the window-grip overlay (`drag_zones.rs`) has one. Reuse it. |
| Docs | S | User guide has no "drag a window to a session" section; `drawer-session-model.md` status line is stale. |
| Cross-host single-window move | L | Per-pane offer (today the unit is a session); pane-id remap on the receiver (install keeps ids); sender remove-from-layout and receiver insert-into-session; a drawer row kind for remote hosts and their sessions (registry discovery + remote session list over the ctl socket); new `Action` on all surfaces; unix only. |
| Cross-host on Windows | not feasible now | No live ConPTY handoff. Only snapshot-and-respawn, which kills the running program. |

## 4. Risks

| Risk | Where | Mitigation |
|---|---|---|
| PTY ownership split mid-move (sender drops, receiver fails) | cross-host | Reuse the stage/commit/rollback protocol; the sender keeps the fd until commit. |
| Pane id collision on the receiver | cross-host | New remap step; `pane_key` changes (instance id differs) so groups (OG) and chat-bridge reply maps see a stale key; document that a cross-host move is a new identity. |
| Group membership after a move | same host | `pane_key` is unchanged by `WindowManageOp::Move` (same process, same generation), so OG static members survive. Cross-host breaks it (see above). |
| Thin client sees only one host | cross-host | Remote rows would be host-side data fetched over the ctl socket and rendered in the host's drawer; the thin client protocol does not change. |
| Attach clients of the source host watching the window | cross-host | The window disappears from their composed screen; acceptable, show a status line "moved to <host>/<session>". |
| `--host-ptys` requirement | cross-host | The receiver must own PTYs (`--host-ptys`), same rule as `session.transfer`. |
| Windows | cross-host | Refuse with the existing ConPTY message; no snapshot fallback for a single window (it would kill the program silently). |
| Drag of a pinned-above-session browser window | same host | A window pinned above the session (milestone 2) has no session; dropping it on a session row *unpins it into that session*. Must be explicit in milestone 2's drop rules. |

## 5. Proposed phases (if worth doing)

| Phase | Scope | Files | Size | Verification |
|---|---|---|---|---|
| DW1 | Polish same-host drag: drop chip on the target session row (reuse `drag_zones` style), refusal status for non-draggable rows (quick terminal: "the quick terminal belongs to its session"), user guide section, fix the stale status line in `drawer-session-model.md`. | `src/wm/drawer/drag.rs`, `src/ui/drawer/*` (highlight only), `docs/user-guide/*`, `docs/plans/drawer-session-model.md` | S | Linux on a remote Linux build host (headless drag tests + TUI goldens behind a non-classic look); macOS GUI check on a Mac. |
| DW2 | Move from a parked session: `WindowManageOp::Move` gains `from_session: Option<String>` (`#[serde(default)]`); window rows for unfolded parked sessions; drag and colon `:window move <id> <target> --from <session>`; RPC/MCP param. Works for tray items and browser windows once milestones 2 and 4 land (restore-then-move inside one `apply`). | `src/wm/window_manage.rs`, `src/wm/drawer/navigator.rs`, `src/wm/drawer/drag.rs`, `src/colon_command/parse_window.rs`, `src/api/rpc_window.rs` | M | Linux on a remote Linux build host; Windows on a VM (same-process move, no PTY handoff, so it must work there too). |
| DW3 (deferred) | Cross-host window move: per-pane offer in `src/daemon/transfer/`, id remap, remote-host drawer rows, `Action::WindowManage(WindowManageOp::MoveToHost { .. })`, all surfaces. Unix only. | `src/daemon/transfer/*`, `src/wm/session_transfer.rs`, `src/wm/drawer/*`, `src/api/rpc_daemon.rs` | L | Linux on a remote Linux build host and macOS on a Mac (fd passing); Windows on a VM only for the refusal path. |

## 6. Owner decisions

1. **Do DW1 and DW2, defer DW3.** Recommended. Cross-host has little value under the one-host-per-user model.
2. **Quick terminal is not draggable into another session.** Recommended: refuse with a reason; it is the session's own
   scratch shell (milestone 3).
3. **Dropping a pinned-above-session browser window on a session row unpins it into that session.** Recommended yes
   (milestone 2 owns the rule).

## 7. As built: DW1

- Drop chip: `WindowManager::drawer_drop_chip(row)` (`src/wm/drawer/drag.rs`) returns `move to <session>` for the row under
  an active window drag whose drop lowers to `WindowManageOp::Move`; the Navigator drawer draws it as `[move to <session>]`
  at the row's right edge. Classic drawer style keeps the existing drop-row highlight only (goldens unchanged).
- Refusal: pressing the quick terminal row and dragging off it sets the toast "the quick terminal belongs to its session"
  and the drop does nothing. Other non-draggable rows stay silent.
- Docs: user guide chapter 11 section "Moving a window into another session"; stale status line in
  `drawer-session-model.md` fixed.
- Defaults relied on: quick terminal is not draggable (decision 2); decision 3 (pinned browser window) belongs to BW.
