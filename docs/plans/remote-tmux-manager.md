# Remote tmux manager (multi-remote ssh-tmux)

Status: implementing on `feat/remote-tmux-manager`. One PR, three ordered commits
(core -> surfaces -> manager window).

## Goal
From an attached `:ssh-tmux` link, create more terminals on that remote (windows, panes,
sessions), list/attach/detach/kill/rename sessions and windows, and run several remotes at
once with clear identity, no cross-talk and independent reconnect.

## Core design
* `WindowManager` keeps ONE active link record (`tmux_link`, `tmux_bridge`, `tmux_control`)
  plus a parked `Vec<LinkSlot>` (`src/wm/tmux_slots.rs`). Existing single-link code is
  unchanged: every operation that needs another slot swaps it into the active fields,
  runs, and swaps back (`with_slot`). `tick_tmux_link` ticks every slot, so each remote
  has its own reconnect state machine, outbound queue, reply FIFO and hydrate.
* Slot identity is `dest/session` (the existing pane badge). Panes belong to exactly one
  slot (primary, bridge-mapped, stale or orphan); the per-slot input pump only touches its
  own panes. Connecting to a different `dest/session` adds a slot instead of failing;
  connecting to the same one reuses it (reconnect).
* Inventory (`src/tmux/inventory.rs`, pure): `list-sessions` / `list-windows -a` replies
  parsed into `RemoteInventory` per slot (capped, sanitised). Refreshed on connect,
  on `%window-*` / `%sessions-changed`, after every mutating op, and by `:tmux refresh`.
* Mutations go through the control channel of the slot (`new-window`, `split-window`,
  `new-session -d`, `kill-*`, `rename-*`, `select-window`); names are validated against a
  closed charset before they reach a tmux command line. New windows/panes appear as
  bilterm panes through the existing bridge mapping. "New session" attaches a new slot
  (`new-session -A`) unless `--detach`.

## Surfaces (UNI-R01, all lower to `Action::RemoteTmux(RemoteTmuxOp)`)
| Surface | Entry |
|---|---|
| colon | `:tmux [manager\|list\|refresh\|new-window\|split\|new-session\|attach\|detach\|kill-session\|kill-window\|rename-session\|rename-window\|select-window]` |
| CLI | `bilterm ctl tmux.list` / `tmux.op` (`bilterm tmux ...` sugar) |
| RPC | `tmux.list`, `tmux.op {op, remote, session, window, name}` (colon string built from validated parts) |
| MCP | `bilterm_tmux {action,...}` |
| keys | leader `t` (manager), leader `T` (new window); chords in `keymap_tables.rs` |
| menu | Window menu: Remote tmux manager / New remote window / Split remote pane |
| window | `Modal::TmuxManager`: remotes -> sessions -> windows tree, TUI and GUI share the renderer |

## Manager window
Modal like Find: rows are the flattened tree. Keys: Up/Down, Enter (attach session /
select window), `n` new window, `s` new session (prefills prompt), `d` detach,
`x` kill (confirm by repeat), `r` rename (prefills prompt), `R` refresh, Esc close.
Mouse: click selects, double-click activates, wheel scrolls.

## Non-goals
Per-remote tmux server auto-discovery, remote tmux layout editing, sharing one ssh
connection between slots (ControlMaster already covers it when configured).
