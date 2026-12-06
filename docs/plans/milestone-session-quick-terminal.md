# Milestone: per-session quick (Quake-style) terminal - design and implementation plan

Status: QT1 DONE (see "QT1 as built" below); QT2-QT4 PLAN. Date: 2026-12-05. Phase prefix: `QT`.
Index: [`milestones-index.md`](milestones-index.md). Depends on: minimize tray (`TR1`) for the `minimize` preset only.

Legend: MUST = gate for merge. SHOULD = default behaviour, configurable. DECISION = owner choice, recommendation in
section 10.

## 1. Goals and non-goals

Owner request (summarised): a Quake-style terminal available in a session, cwd-aware of all directories active in the
session's windows, with a selector to pop around quickly; for manual commands that do not fit an AI coding-agent
session (MCP server setup, `cp`, `mkdir`, `sudo`, installs) or general use; a session hotkey; quick sizing: full,
half-vertical, half-horizontal, corners TL/TR/BL/BR, float, minimize.

Goals:

1. **One quick terminal per session**, created lazily on first toggle, kept alive while hidden, parked with its session.
2. **Hotkey** toggles the active session's quick terminal (the existing quake chords, now session-scoped).
3. **cwd awareness**: collect the cwds of every window in the session (live and parked panes of that session), deduped
   and ranked, each with its source (OSC 7, `/proc`, tracked `cd`).
4. **Fuzzy selector** (nucleo) over those dirs; choosing one changes the quick terminal shell's directory, safely.
5. **Sizing presets**: drop (today), full, half-horizontal (top half), half-vertical (right half), corners TL/TR/BL/BR,
   float (movable, resizable), minimize (to the tray, milestone 4).
6. **Human-first safety**: password prompts behave like any pane (`!ECHO LOCK`); API callers cannot type into a quick
   terminal by default; agents and group fan-out never target it.
7. **Session host / mux**: quick terminals live in the host, survive detach/attach, are shared by attach clients.

Non-goals (v1): several quick terminals per session; a quick terminal for a remote (SSH) cwd (remote dirs are listed
but cannot be jumped to); privilege escalation helpers (bilterm never stores or types passwords).

## 2. Current state (what exists, what is missing)

| Need | Exists today | Gap |
|---|---|---|
| Quick terminal | `QuickTerminal { pane, visible, height_pct }` (`src/wm/quick_terminal.rs:100-105`), `new_headless` (:108), `spawn` (:119, default `PtyConfig`: no cwd), `toggle` (:132), `overlay_rect` (:137, top-anchored, full width, 20..=80%). Lines 1-94 of the file are unrelated helpers (`inset_window_frame`, `rect_contains`, SGR mouse encoding). | One instance per `WindowManager`: field `quick_terminal` (`src/wm/mod.rs:230`, built at :408-417, accessors :618-620, `toggle_quick_terminal` :1056). Not in `BackgroundSessionState` (`src/wm/window_manage.rs:133`) or `SavedWorkspaceSession` (`src/wm/session.rs:100`): every session shares it. Only a top drop-down geometry. |
| Toggle surfaces | `Action::QuakeToggle` (`src/action.rs:74`); `:quake`/`:guake` (`src/colon_command/parse.rs:312`, `execute_wm.rs:236`); leader `q` `` ` `` `~` `F10`, `Alt+``, `Ctrl+Space`, `Ctrl+\`, `F10` (`src/input/keymap_tables.rs:87-90,216-219`); menu click (`src/input/mouse.rs:773`); drawer row `DrawerRowKind::QuickTerminal` (`src/wm/drawer.rs:164,645-655`). | No RPC/MCP method (only via `wm.command` / `bilterm_colon_command`). Title-badge clicks mutate state directly without an `Action` (`src/input/mouse_wm.rs:352-363`: `visible = false`, `height_pct` 40 <-> 90, and 90 is then clamped to 80): a UNI-R01 gap. Drag-resize sets `height_pct` (`mouse_wm.rs:669`, `WmMouseDrag::ResizeQuickTerminal`, `src/wm/z_stack.rs:49`). |
| Rendering | Drawn after panes and drawer preview, before the menu bar (`src/ui/mod.rs:790-816`); snapshot `src/ui/renderer.rs:46,90-119`; GUI pixels `src/wm/host_gui_pixels.rs:105,174`. `Focus::Quick` while visible (`src/wm/mod.rs:741`). | One geometry. |
| Host | Host WMs get a real quake shell via `apply_host_parity_defaults` (`src/wm/host_parity.rs:31-35`). | Not per session; not in live restart/transfer bundles. |
| Pane cwd | `CompositePane::resolve_cwd` (`src/pane/mod.rs:814`) -> `resolve_pane_cwd` (`src/pane/scroll.rs:682-703`): OSC 7 (`vt.reported_cwd`), Linux `/proc/<fg pgid>/cwd` then `/proc/<child>/cwd`, `tracked_cwd` (from submitted `cd`, `scroll.rs:724-750`), process `current_dir()`. Shell integration emits OSC 7 for bash/zsh/fish (`src/pty/shell_integration.rs`). macOS `lsof -d cwd` probe exists only in `src/wm/session_find/probe.rs:144-176`. Remote panes trusted only with OSC 7 (`src/wm/registry/live.rs:125-135`). | No API that lists the cwds of all panes (`pane.list` has no cwd, `src/api/rpc_agent_ctl.rs:216-243`). No source label from `resolve_cwd`. macOS/Windows live panes without OSC 7 fall back to the tracked `cd`. |
| Fuzzy picker | `nucleo-matcher` 0.3 (`Cargo.toml:39`); `:find` modal: `Modal::Find{kind,query,selected}`, `FindKind` agent/session/history (`src/wm/find_cmd.rs`), keys `src/input/find_modal.rs`, render `src/ui/find_ui.rs` (`FindLayout` :62), ranking `src/wm/registry/rank.rs:30`. | No directory kind. |
| Password prompts | `LineDisciplineState::is_password_prompt` (`src/pty/line_discipline.rs:53`) + canvas heuristic `src/pane/password_prompt.rs`; `CompositePane::is_password_prompt` (`scroll.rs:570`), `is_injection_password_locked` (:583); during echo-off the floating prompt hides and keys go raw (`effective_routing_mode`, `src/pane/mod.rs:793`); OIA `!ECHO LOCK` (`src/ui/oia.rs:112`); `submit_command` records nothing for `PasswordInput` (`src/pane/mod.rs:313`); `pane.send` refuses echo-locked panes unless `allow_echo_lock` (`rpc_agent_ctl.rs:70-82`). | Applies to the quick terminal as-is; the hidden-while-prompting case needs a reminder. |
| Changing a shell's dir | Nothing: no `cd` injection helper. | New, with quoting per shell and an idle-prompt check. |

## 3. Design

### 3.1 Per-session ownership

- `QuickTerminal` stays the type; it moves to session scope. The WM field `quick_terminal` becomes the **active
  session's** quick terminal (`Option<QuickTerminal>`, `None` until first toggle), and `BackgroundSessionState` gains
  `quick_terminal: Option<QuickTerminal>`. `switch_to_session_preserving_panes` (`src/wm/window_manage_bulk.rs:531`)
  swaps it in and out with the panes, so visibility, preset and PTY follow the session.
- `[quick_terminal] scope = "session" | "global"` (DECISION 1). `global` keeps today's single shared instance.
- Lazy spawn: the first toggle in a session spawns the shell in the session's **focused window's cwd** (else `$HOME`),
  using the user's shell from config. Headless test WMs keep `new_headless`.
- The helpers in `quick_terminal.rs:1-94` move to `src/wm/pane_geometry.rs` (pure move, no behaviour change) so the
  quick terminal module has room for presets and stays cohesive.

### 3.2 Sizing presets

`QuickPreset`:

| Preset | Rect (inside the workspace area, after drawer/tray carving) | Notes |
|---|---|---|
| `drop` | top, full width, `height_pct` (20..=80, default 40) | Today's behaviour; default. |
| `full` | whole workspace area | Like zoom. |
| `half-h` | top half: full width, 50% height | "half-horizontal" = split by a horizontal line; top edge (drops from the top like Quake). `half-h bottom` via colon. |
| `half-v` | right half: 50% width, full height | "half-vertical" = split by a vertical line; right edge. `half-v left` via colon. |
| `tl` `tr` `bl` `br` | the quarter at that corner (50% x 50%) | |
| `float` | centered 60% x 60% by default; then the last moved/resized rect | Title drag moves, `◢`/border drag resizes (extends `WmMouseDrag::ResizeQuickTerminal` with a move variant). |
| `minimize` | not drawn; an item in the tray | Needs TR1; before TR1 it behaves as hide. |

- `QuickTerminal::rect(preset, area)` replaces `overlay_rect`; one pure function used by the renderer, the mouse hit
  tests and the PTY resize. The PTY is resized on every preset change.
- Preset and float rect are per quick terminal (so per session) and saved in the session file (3.6).
- The frame title row shows ASCII chips when wide enough: `[drop][full][=][|][TL][TR][BL][BR][flt][_][x]`; a right-click
  on the frame opens the same list as a menu. Each chip lowers to an `Action`.

### 3.3 cwd collection

`WindowManager::session_cwds(session) -> Vec<CwdEntry>`; `CwdEntry { path, source: Osc7|Proc|Lsof|Tracked|Spawn,
windows: Vec<PaneId>, local: bool, last_focus_seq }`:

- Sources: every window of the session (active session: `panes`; parked: `BackgroundSessionState.panes`), the quick
  terminal's own cwd, and editor windows' `cwd`. `resolve_pane_cwd` is refactored to also return its source
  (`resolve_pane_cwd_with_source`) without changing `resolve_cwd`'s result.
- macOS: when a local pane has no OSC 7, use the existing `session_find/probe.rs` `lsof -d cwd` probe, rate-limited (at
  most once per pane per 5 s, run off the render path, cached). Windows: OSC 7 or tracked only (documented).
- Remote panes (SSH/tmux transport): listed with `host:` prefix and `local: false`; not selectable for `cd` (greyed,
  reason "remote").
- Dedup by canonical path; rank: focused window's cwd first, then by most recent focus, then by number of windows; also
  add each entry's git repository root as a secondary entry when it differs (DECISION 3, default on), found by walking up
  for `.git` with a depth cap of 32 and no process spawn.
- Paths are sanitised for display (`sanitize_display`); never sent anywhere except the local picker and RPC reads.

### 3.4 Selector and jumping

- `FindKind::Dir` added to the `:find` modal (reuses `find_cmd.rs`, `find_modal.rs`, `find_ui.rs`, nucleo ranking).
  Rows show path, source tag and window refs (`w1:p2`). Opened by `:quake cd` (no arg), Window mode `g` when the quick
  terminal is focused, or the `[cd]` chip.
- Choosing a row applies `Action::QuickTerminal(QuickOp::Cd { path })`, which:
  1. refuses if the path is not local, does not exist, is not a directory, or contains a control character or newline;
  2. refuses (status line "quick terminal busy") unless the shell is idle at a prompt: OSC 133 says prompt (or no OSC
     133 and foreground pgid == shell pid), not in alternate screen, not `is_password_prompt`, floating prompt empty;
  3. writes one line through the quick terminal's `submit_command` path, quoted for the shell: POSIX sh/bash/zsh/fish
     `cd -- '<path with ' escaped as '\''>'`, PowerShell `Set-Location -LiteralPath '<path with ' doubled>'`, cmd.exe
     `cd /d "<path>"` (refuse paths containing `"` or `%` for cmd);
  4. shows the quick terminal if hidden and focuses it.
- `QuickOp::Cd { path, new: true }` (`:quake cd <dir> --new`) instead respawns the quick terminal shell in that dir
  (useful when the shell is busy); asks for confirmation if the shell has a foreground job.

### 3.5 Password prompts and `sudo`

- The quick terminal is a normal PTY pane: `!ECHO LOCK` detection, raw key routing during echo-off, hidden floating
  prompt, no history record of the typed secret, and the redaction classifier for history all apply unchanged.
- Hiding the quick terminal while it shows a password prompt keeps the PTY waiting; a reminder badge `QT:PW` shows on the
  status row (and on its tray item when minimized) until the prompt clears. Toggling it back focuses it in raw mode.
- `sudo` credential caching is per TTY by default (`tty_tickets`); each session's quick terminal has its own TTY, so
  authenticating in one does not authorise another. Documented, not changed.
- **API writes are off by default**: `quick.cd`, `quick.send` and any method that writes to the quick terminal are
  refused over RPC/HTTP/MCP unless `[api] allow_quick_terminal_write = true` (default false); local keys, mouse and
  colon (typed by the user) always work. Reads (`quick.state`, `quick.cwds`) are always allowed. Rationale: it is the
  human's root-capable scratch shell.
- The quick terminal is never a target of `agent.*`, `pane.send`, group fan-out (OG5) or the chat bridge: it has no
  pane id in `pane.list` (id `0` stays reserved) and a test asserts that `pane.send {pane_id: 0}` is refused.

### 3.6 Persistence

- Session TOML: `SavedWorkspaceSession.quick_terminal: Option<SavedQuickTerminal { preset, float_rect, cwd,
  visible: false }>` (`#[serde(default, skip_serializing_if = "Option::is_none")]`). Restore does not spawn the shell
  until the first toggle; it then starts in the saved cwd. Scrollback is not saved (it may contain secrets typed around
  `sudo`).

### 3.7 Session host, mux attach and daemon behaviour

- The host owns all quick terminals (they are in its WM); a thin client toggles through the host (`QuickOp` via the
  attach input path, same as every key).
- **Detach/attach**: quick terminals keep running and keep their visibility and preset; reattach shows the same frame.
- **Several attach clients**: they share the composed screen, so the session's quick terminal visibility is shared;
  read-only clients cannot toggle, type, resize or `cd` (ro input is dropped host-side, as for panes).
- **`daemon restart --live` and `session.transfer`**: DECISION 4. Recommended: include each session's quick terminal PTY
  in the handover bundle as a session-attached extra (fd passed like a pane, unix only), keyed by session name; when the
  receiver is older or on Windows, respawn it in its last cwd and report `quick_terminal: respawned`.
- The host parity default (`host_parity.rs:31-35`) stops eagerly spawning a global quake shell when `scope = "session"`
  (lazy spawn instead), saving one shell per host.

## 4. Surfaces (UNI-R01)

New `Action::QuickTerminal(QuickOp)`; `Action::QuakeToggle` stays as an alias that lowers to `QuickOp::Toggle`.
`QuickOp`: `Toggle | Show | Hide | Focus | Size(QuickPreset) | SetFloatRect | Cd { path, new } | Picker | Minimize |
Restore`.

| Capability | Mouse | Keys | Colon | RPC / ctl | MCP | CLI |
|---|---|---|---|---|---|---|
| Toggle (session) | menu, drawer row, `[x]` chip | existing quake chords (`Alt+``, `Ctrl+Space`, `Ctrl+\`, `F10`, leader `q`) | `:quake` / `:quake show\|hide` | `quick.toggle` | `bilterm_window_manage` action `quick_toggle` | `bilterm ctl quick.toggle` |
| Size preset | title chips, frame menu, drag (float) | Window mode (quick terminal focused): `F` full, `H` half-h, `V` half-v, `Y` TL, `U` TR, `B` BL, `N` BR, `O` float, `_` minimize, `D` drop | `:quake size drop\|full\|half-h [bottom]\|half-v [left]\|tl\|tr\|bl\|br\|float\|min` | `quick.size` | action `quick_size` | `bilterm ctl quick.size` |
| List session cwds | - (picker shows them) | - | `:quake cwds` | `quick.cwds {session?}` (read) | action `quick_cwds` | `bilterm ctl quick.cwds` |
| Jump (picker) | `[cd]` chip, row click | Window mode `g`; `Enter` in picker | `:quake cd` / `:quake cd <dir> [--new]` | `quick.cd` (gated, 3.5) | action `quick_cd` (gated) | `bilterm ctl quick.cd` (gated) |
| Minimize / restore | `[_]` chip; tray item click | Window mode `_`; tray keys (milestone 4) | `:quake min`, `:quake restore` | `quick.size {preset: "min"}` | action `quick_size` | ctl |
| State | - | - | `:quake state` | `quick.state` | action `quick_state` | ctl |

MCP tool count stays 35 (actions on `bilterm_window_manage`). The title-badge clicks in `mouse_wm.rs:352-363` are
rewritten to lower to `QuickOp` (fixes the existing UNI-R01 gap).

## 5. Files

New: `src/wm/quick_terminal/{mod.rs, preset.rs, cwds.rs, cd.rs, op.rs}` (the current `quick_terminal.rs` becomes
`quick_terminal/mod.rs`; helpers move to `src/wm/pane_geometry.rs`), `src/colon_command/parse_quick.rs`,
`src/api/rpc_quick.rs`, `src/ui/quick_terminal_ui.rs` (the block now inline in `src/ui/mod.rs:790-816` moves here),
`tests/quick_terminal_*.rs`.

Shared: `src/wm/mod.rs` (field type change + re-exports), `src/wm/window_manage.rs` (`BackgroundSessionState` field),
`src/wm/window_manage_bulk.rs` (swap on switch), `src/wm/session.rs` (`SavedQuickTerminal`), `src/wm/host_parity.rs`,
`src/action.rs`, `src/action_tests.rs`, `src/colon_command/parse.rs`, `src/colon_command/execute_wm.rs`,
`src/input/mouse_wm.rs`, `src/input/window_mode_tables.rs`, `src/wm/find_cmd.rs`, `src/input/find_modal.rs`,
`src/ui/find_ui.rs`, `src/pane/scroll.rs` (cwd source), `src/ui/mod.rs`, `src/ui/renderer.rs`, `src/wm/drawer.rs`,
`src/api/rpc.rs`, `src/api/rpc_dispatch.rs`, `src/api/mcp.rs`, `src/config/*` (`[quick_terminal]`, `[api]
allow_quick_terminal_write`), `src/pane/completion.rs`, `src/command_registry.rs`, `src/ui/help_catalog_data.rs`,
`src/daemon/transfer/*` and `src/wm/session_transfer.rs` (QT4), `docs/user-guide/03-window-manager-and-z-stack.md`.

## 6. Phases

Every phase: tests first; headless; `scripts/verify.sh` PASS; ARCH-R04; parity tests; classic goldens unchanged (the
quick terminal is hidden in every classic golden; `drop` stays the default preset and renders byte-identically).

| Phase | Depends on | Scope | Files (first-touch) | Tests and exit criteria |
|---|---|---|---|---|
| **QT1** | none (runs now) | Per-session ownership + lazy spawn in focused cwd; `[quick_terminal] scope`; presets except `minimize`; `QuickOp` + all surfaces for toggle/size/state; title chips + frame menu; mouse badge clicks lowered to `Action`s; session TOML preset/cwd; module split. | New `src/wm/quick_terminal/{mod,preset,op}.rs`, `src/wm/pane_geometry.rs`, `src/colon_command/parse_quick.rs`, `src/api/rpc_quick.rs`, `src/ui/quick_terminal_ui.rs`, `tests/quick_terminal_surfaces.rs`. Shared `wm/mod.rs`, `window_manage.rs`, `window_manage_bulk.rs`, `session.rs`, `host_parity.rs`, `action.rs`, `parse.rs`, `execute_wm.rs`, `mouse_wm.rs`, `window_mode_tables.rs`, `ui/mod.rs`, `rpc.rs`, `rpc_dispatch.rs`, `mcp.rs`, config. | Preset rect table test (every preset x 3 area sizes, no zero-size rects); switch sessions keeps separate quick terminals (headless: write marker in one, absent in other); `scope = global` regression; parity key/colon/RPC/MCP/mouse; `drop` golden byte-identical to today. |
| **QT2** | QT1 | cwd collection (3.3) with sources, macOS `lsof` fallback, git roots; `FindKind::Dir` picker; `QuickOp::Cd` with idle check and quoting; `[api] allow_quick_terminal_write`; `quick.cwds`, `quick.cd`. | New `src/wm/quick_terminal/{cwds,cd}.rs`. Shared `find_cmd.rs`, `find_modal.rs`, `find_ui.rs`, `pane/scroll.rs`, `rpc_quick.rs`. | Quoting table (spaces, quotes, unicode, leading `-`) per shell; refusals: busy, echo-lock, alt-screen, remote, missing dir, control chars; API write gate refusal + allowed when set; dedup/rank test; `pane.send {pane_id:0}` refused. |
| **QT3** | QT1, TR1 | `minimize` preset to the tray; `QT:PW` reminder badge on status row and tray item. | `src/wm/quick_terminal/preset.rs`; shared tray API (`src/wm/tray/*`, milestone 4). | Minimize/restore keeps PTY; badge shows while password prompt pending (fake echo-off line discipline in headless test). |
| **QT4** | QT1 | Host behaviour: lazy spawn on hosts, multi-client and ro tests, quick terminal fds in live restart / transfer bundles (unix), respawn fallback. | Shared `src/daemon/transfer/*`, `src/wm/session_transfer.rs`, `src/pty/handover.rs` call sites. | Attach golden: ro client cannot toggle; restart `--live` keeps the quick terminal shell pid (unix); Windows respawn path reported. |

## 7. Verification hosts

| Phase | Linux on a remote Linux build host | macOS GUI checks on a Mac | Windows on a VM |
|---|---|---|---|
| QT1 | verify.sh, goldens, parity | GUI presets + float drag | build; presets in console TUI |
| QT2 | verify.sh; `/proc` cwd tests | `lsof` fallback, PowerShell n/a | PowerShell and cmd quoting tests, tracked-cwd only |
| QT3 | verify.sh | tray item for quick terminal in GUI | headless tests |
| QT4 | verify.sh with `--host-ptys` attach tests, live restart | live restart on macOS (fd passing) | respawn fallback |

## 8. Collisions with other milestones

| Shared file | Other owner | Collision | Merge order / rule |
|---|---|---|---|
| `src/wm/mod.rs` (1154) quick terminal field, `Focus::Quick` | BW4 (above layer), TR | Field type change here, new fields there. | QT1 first (it changes an existing field); others rebase. QT1 must be net <= +5 lines in `wm/mod.rs` (it moves code out). |
| `src/wm/window_manage.rs` `BackgroundSessionState`, `window_manage_bulk.rs` switch | BW2/BW3 (`float_layer`, `region_pins` parked), TR (tray items parked) | All add parked per-session fields and swap them on switch. | QT1 -> TR1 -> BW2. Each adds its field and one swap line; a shared helper `park_session_extras`/`unpark_session_extras` is introduced by QT1 so later milestones add one line each. |
| `src/wm/session.rs` (895) | TR, BW | `#[serde(default)]` fields on `SavedWorkspaceSession`. | QT1 -> TR1 -> BW1; additive. |
| `src/ui/mod.rs` (1012) 790-816 | TR (tray strip), BW2/BW4 (layers) | Overlay order. | QT1 moves the quick terminal block into `src/ui/quick_terminal_ui.rs` (net negative lines in `ui/mod.rs`), then TR1 and BW2 add one call each. Z-order fixed in the browser plan section 8. |
| `src/input/window_mode_tables.rs` | TR (`_`, `+`, `T`), BW (`W`, `O`, `P`, `A`), AV (`G`) | Key allocation; `O` and `_` shared meaning. | Index chord table. `_` = "minimize focused window" for every window kind (TR owns the action; QT maps it to `QuickOp::Minimize` when the quick terminal is focused). `O` = float the focused window (BW for session windows, QT preset `float` for the quick terminal). |
| `src/wm/find_cmd.rs`, `src/ui/find_ui.rs` (570) | none planned | `FindKind::Dir`. | QT2 only. |
| `src/wm/drawer.rs` `DrawerRowKind::QuickTerminal` | research DW1 | DW1 makes it explicitly non-draggable. | Either order. |
| `src/daemon/transfer/*`, `src/wm/session_transfer.rs` | BW4 (`kept_above`), research DW3 | Bundle contents. | QT4 -> BW4; DW3 deferred. |

## 9. Risks

| Risk | Mitigation |
|---|---|
| `cd` typed into a busy program (e.g. a running installer prompt) | Idle check (3.4 step 2); refuse, never queue. |
| Injection into a root shell over the API | Write gate default off; quick terminal not addressable as a pane. |
| Per-session shells cost resources | Lazy spawn; hosts no longer spawn a global one eagerly. |
| Users relied on one shared quick terminal | `scope = "global"` keeps it. |
| macOS `lsof` cost | Rate limit + cache, off the render path. |
| Secrets in saved scrollback | Quick terminal scrollback never saved. |

## 10. Owner decisions

1. **Scope default.** Recommended `session` (the request), `global` available.
2. **Half presets' edges.** Recommended `half-h` = top half, `half-v` = right half; the other edges via colon args.
3. **Add git repository roots to the picker.** Recommended yes.
4. **Quick terminal across `restart --live` / transfer.** Recommended: hand over the PTY on unix, respawn in cwd
   elsewhere.
5. **API writes to the quick terminal.** Recommended off by default (`allow_quick_terminal_write = false`).
6. **Busy shell on jump.** Recommended refuse with a status message; `--new` respawns.

## 11. QT1 as built

Done: module split (`src/wm/quick_terminal/{mod,preset,op}.rs`, helpers in `src/wm/pane_geometry.rs`), per-session
ownership (`BackgroundSessionState.quick_terminal`, swapped in `park_active_session` / `activate_parked_session`),
`[quick_terminal] scope = "session" | "global"` (default `session`), lazy spawn on first toggle in the focused window's
cwd (initial session and hosts included), presets `drop full half-h[ bottom] half-v[ left] tl tr bl br float`
(`quick_rect`, one pure function), `Action::QuickTerminal(QuickOp)` (`Toggle Show Hide Focus Size DropHeight
SetFloatRect State`; `QuakeToggle` stays and lowers to `Toggle`), `:quake ...`, RPC `quick.toggle|size|state`, MCP
`bilterm_window_manage` actions `quick_toggle|quick_size|quick_state`, Window-mode size keys (only while the quick
terminal is focused), title chips (96+ columns), mouse badge clicks and the border drag now lower to `Action`s,
session TOML `quick_terminal = { preset, float_rect, cwd }` (omitted while default and unused), UI block moved to
`src/ui/quick_terminal_ui.rs`.

Deviations: no frame right-click menu and no float move/resize drag (float geometry is set with `:quake size float x y w h`
or `quick.size`); the zoom badge now toggles `full` <-> `drop` (was 40% <-> 90%); no shared
`park_session_extras` helper (one field-init line and one `if let` line in the park/activate fns instead); `minimize` is
QT3; the drop-down border drag only starts for the `drop` preset. Defaults relied on: decisions 1-6 recommended values
(scope `session`, half-h top / half-v right).
