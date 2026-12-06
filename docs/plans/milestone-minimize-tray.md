# Milestone: minimize tray inside the session window - design and implementation plan

Status: TR1 DONE (see As built below); TR2..TR4 not started. Date: 2026-12-05. Phase prefix: `TR`.
Index: [`milestones-index.md`](milestones-index.md). Consumers: quick terminal (`QT3`), browser window (`BW4`
above-layer items), drag research (`DW2`).

Legend: MUST = gate for merge. SHOULD = default behaviour, configurable. DECISION = owner choice, recommendation in
section 10.

## 1. Goals and non-goals

Owner request: "need to add a minimize tray within session window."

Goals:

1. **Minimize** any session window (terminal, editor, browser window), the session's quick terminal, and above-session
   (pinned) windows into a tray; **restore** puts it back where it was (tile position, tab position, float rect, region
   pin).
2. **Tray rendering** in the TUI and the GUI (and therefore in both thin clients, which paint the host's frame): one
   strip inside the session's workspace area, visible only when it holds items (DECISION 2).
3. **Keyboard and mouse** interaction on every surface (UNI-R01), with the tray as a keyboard-focusable side window.
4. **Persistence**: minimized state survives session park/switch, save/restore and host restart.
5. Minimized windows keep running: PTY output, agent state, bells and attention keep updating, shown as tray badges.

Non-goals (v1): minimizing utility side windows (AGENTS list, traffic monitor, etc.: they have their own dismiss/dock;
TR4 may add them); a system tray / OS notification area icon; thumbnails of window contents in the TUI (the GUI may show a
tooltip preview later through the existing drawer preview).

## 2. Current state (what exists, what is missing)

| Need | Exists today | Gap |
|---|---|---|
| Per-window minimize | `FloatingWindowGeometry.minimized` (`src/wm/z_stack.rs:54-61`, serde, saved in `SavedWorkspaceSession.z_geometries` `src/wm/session.rs:109`); `ZStack::toggle_minimize` / `is_minimized` (:154-161); collapses to a 3-row title bar in Stacked (`compute_cascade_rects`, :254) and in Tiled via `apply_tiled_rect` (:283-290); `WindowManager::toggle_minimize_pane` (:533) also forces Tiled -> Stacked and un-zooms. | A collapse, not a tray: the window still occupies space. No `Action`: only reached from the `[_]` title badge click (`src/input/mouse_wm.rs:386-395`) and the drawer preview (`src/wm/drawer/preview.rs:323,341`), so there is no key, colon, RPC or MCP path (UNI-R01 gap). `isMinimized` is exported in `src/api/view_model.rs:89`. |
| Badge glyphs | `minimize_badge` `[_]` / ` ─ ` (`src/ui/glyphs.rs:34-136`, `src/ui/visual_style.rs:240`), drawn in `src/ui/chrome.rs:350-360`. | Reused as the tray minimize control. |
| Other "minimize" | `:drawer minimize` = drawer to zero width (`src/colon_command/parse_visual.rs:962`); AGENTS list minimize badge = dismiss (`src/wm/agents_list_cmd.rs:30`, `src/input/agents_list.rs:127`). | Unrelated; unchanged. |
| Strip carving | `effective_workspace_area` (`src/wm/drawer.rs:464`) subtracts the drawer, then `subtract_docked_panels` (`src/wm/panel_dock.rs:159`). Float tray drop zone (a 3-row box bottom right) exists only as a drag target (`src/wm/window_drag.rs:72-78`). | No persistent strip for items. |
| Removing a window from the layout but keeping it alive | `SplitTree::remove_leaf` (`src/wm/split_tree.rs:82`); parked sessions keep live panes (`BackgroundSessionState`, `src/wm/window_manage.rs:133`). | No "alive but not laid out" state inside the active session. |
| Empty session | `is_session_empty`, `enter_empty_session`, `keeps_empty_session` (`src/wm/session_empty.rs:22-80`), `:session on-empty keep|end`. | Minimizing the last window must not count as empty (it would end the session under `on-empty end`). |
| Side-window pattern | Guide 6c/6e2: state + `Op` + geometry + ui + keys + mouse planner; `KeyboardOwner` (`src/wm/keyboard_focus.rs:19-39`). | New `KeyboardOwner::Tray`. |

## 3. Design

### 3.1 Model

```
TrayState (per session; parked with the session)
  items: Vec<TrayItem>            // display order
  focused: bool, cursor: usize
TrayItem
  target: TrayTarget              // Window(PaneId) | QuickTerminal
  restore: RestoreHint            // where to put it back
  minimized_at_seq: u64           // for "restore last"
WorkspaceTray (workspace-level, for above-session windows, BW4)
  items: Vec<TrayItem>            // target = Above(PaneId)
```

`RestoreHint`:

| Was | Hint | Restore |
|---|---|---|
| Tiled leaf | neighbour pane id + split direction + side + ratio (taken from the `SplitTree` before `remove_leaf`) | Split the neighbour again with the same direction/side/ratio; if the neighbour is gone, split the focused window (vertical). |
| Tab (Tabbed mode) | tab index | Insert at that index (clamped). |
| Stacked / float layer | `FloatingWindowGeometry` rect | Same rect (clamped to the area). |
| Region pin (BW3) | edge + size | Re-pin unless the edge is taken; else float. |
| Zoomed | zoom flag | Restore, then zoom again. |
| Quick terminal | its `QuickPreset` | Show with that preset. |

A minimized window stays in `WindowManager.panes` (it keeps its pane id, `pane_key`, PTY, VT worker, agent tracking and
group membership) but is excluded from layout: removed from the split tree / tab order / float layer, skipped by
`compute_workspace_rects`, focus cycling and `Ctrl+Alt+X` rings. `pane.list` reports `"minimized": true`.

### 3.2 Relation to the existing collapse

- `[tray] enabled` (DECISION 1): `true` by default in modern profiles, `false` under the Legacy key profile and classic
  looks. With the tray disabled the `[_]` badge keeps today's collapse exactly (classic goldens unchanged).
- With the tray enabled, the `[_]` badge, Window mode `_`, `:window minimize` and the drawer preview all minimize to the
  tray. The collapse stays reachable as `:window shade` (renamed, same `toggle_minimize_pane` code) so nothing is lost.
- Old session files with `z_geometries[*].minimized = true` load as collapsed when the tray is disabled and as tray items
  when it is enabled (migration on load, no file rewrite until the next save).

### 3.3 Rendering

- A 1-row strip at the **bottom** of the session workspace area (DECISION 2: bottom, configurable `top`), carved in
  `effective_workspace_area` in this order: drawer -> tray -> region pins (BW3) -> docked panels. The strip is not carved
  when the tray is empty (unless `[tray] always = true`), so layouts are byte-identical when nothing is minimized.
- TUI (`src/ui/tray_ui.rs`): `TRAY` label then items `[3 claude !B]`, `[7 WEB github]`, `[Q quick PW]`, `[^ docs]`
  (above-layer items prefixed `^`, drawn first). Overflow scrolls with `<` `>` markers. ASCII only; names through
  `sanitize_display`; widths from the theme glyph pack. Focused tray: cursor item in the selected-row style of
  `src/ui/drawer/highlight.rs`.
- Badges per item: `!` attention, `B` blocked, `E` errored, `D` done (agent state), `*` new output since minimize (bell or
  output), `PW` password prompt waiting (quick terminal, QT3).
- GUI (`src/ui/tray_gui.rs`): same layout in scaled cells as vector chips (pattern `traffic_monitor_gui.rs`); hover shows
  the title in full. Thin clients paint the host frame, so nothing changes in `src/attach` or `src/thin`.
- Geometry, layout and hit testing live only in `src/wm/tray/geometry.rs` (`TrayLayout::compute`, `hit`).

### 3.4 Interaction

`Action::Tray(TrayOp)`; `TrayOp`: `Minimize { target: Option<TrayTarget> }` (focused when `None`) | `Restore { item:
Option<usize>, target: Option<TrayTarget> }` | `RestoreLast` | `RestoreAll` | `MinimizeOthers` | `Close { item }` |
`Reorder { item, to }` | `Focus` | `Blur` | `Next` | `Prev` | `Toggle` (show/hide the strip without changing items).
`colon_form()` is the exact inverse of the parser.

- Minimizing the focused window moves focus to the next window in z/order; minimizing the last visible window leaves an
  empty workspace with the tray (never `enter_empty_session`, and `on-empty end` does not fire while the tray has items).
  `is_session_empty` keeps meaning "no windows at all".
- Restore focuses and raises the window and releases the keyboard to it (guide 6e2 convention).
- Closing a tray item goes through `WindowManager::remove_pane(id)` and its exit guards (running command confirm).
- Agent attention on a minimized window: the tray badge updates; the attention notifier (`src/wm/attention.rs`) treats it
  as a background window, as it does for parked sessions.

### 3.5 Persistence

- Session TOML: `SavedWorkspaceSession.tray: Vec<SavedTrayItem { pane_id, restore }>` (`#[serde(default,
  skip_serializing_if = "Vec::is_empty")]`); minimized windows are saved in `panes` as usual. Quick terminal tray state
  is saved inside `SavedQuickTerminal` (QT plan 3.6) as preset `min`.
- Parked sessions carry their `TrayState` in `BackgroundSessionState` (one field, swapped by the shared
  `park_session_extras` helper introduced by QT1).
- Above-layer tray items persist in `pinned.toml` (BW4) as `minimized = true`.
- Live session transfer and `restart --live`: tray state travels with the session bundle (it is part of the session
  snapshot); no new wire fields beyond the snapshot.

## 4. Surfaces (UNI-R01)

| Capability | Mouse | Keys | Colon | RPC / ctl | MCP | CLI |
|---|---|---|---|---|---|---|
| Minimize focused / given window | `[_]` title badge; window menu | Window mode `_` | `:window minimize [<id>]` (alias `:min`) | `tray.minimize {window_id?}` | `bilterm_window_manage` action `minimize` | `bilterm ctl tray.minimize` |
| Restore item | click item; double-click drawer row | tray focused: `Enter`, digits `1`-`9`; Window mode `+` = restore last | `:window restore [<id>\|last\|all]`, `:tray restore <n>` | `tray.restore {item?\|window_id?\|last\|all}` | action `restore` | ctl |
| Focus tray | click `TRAY` label | Window mode `T`; tray in the `:focus` ring | `:tray focus` | `wm.command` | `bilterm_colon_command` | ctl |
| Navigate | wheel over strip scrolls | `Left`/`Right`/`Home`/`End`, `Esc` blur | `:tray next\|prev` | `wm.command` | same | same |
| Close item | right-click menu "Close" | tray focused: `x` | `:tray close <n>` | `tray.close` | action `tray_close` | ctl |
| Reorder | drag item along the strip | tray focused: `Shift+Left/Right` | `:tray move <n> <to>` | `tray.move` | action `tray_move` | ctl |
| Minimize others / restore all | menu | Window mode: none (colon/palette only) | `:window minimize others`, `:window restore all` | `tray.minimize {others:true}` | action `minimize` | ctl |
| List | - | - | `:tray list` | `tray.list` (read) | action `tray_list` | `bilterm ctl tray.list` |
| Shade (old collapse) | `[_]` when tray disabled | - | `:window shade [<id>]` | `window.shade` | action `shade` | ctl |

`window.list` / `pane.list` gain `minimized: bool`. MCP tool count stays 35 (actions on `bilterm_window_manage`). The
existing badge click and the drawer preview un-minimize are rewritten to lower to `TrayOp` / `shade` actions (closes the
UNI-R01 gap).

## 5. Files

New: `src/wm/tray/{mod.rs, op.rs, geometry.rs, restore.rs, persist.rs}`, `src/ui/tray_ui.rs`, `src/ui/tray_gui.rs`,
`src/input/tray_keys.rs`, `src/input/tray_mouse.rs`, `src/colon_command/parse_tray.rs`, `src/api/rpc_tray.rs`,
`tests/tray_*.rs`.

Shared: `src/action.rs`, `src/action_tests.rs`, `src/colon_command/parse.rs`, `src/colon_command/parse_window.rs`
(`:window minimize|restore|shade`), `src/colon_command/execute_wm.rs`, `src/wm/mod.rs` (`compute_workspace_rects`
skip; +1 field `workspace_tray` only in TR3), `src/wm/z_stack.rs` (`toggle_minimize_pane` -> shade naming, focus
skip), `src/wm/split_tree.rs` (neighbour/ratio query for `RestoreHint`), `src/wm/tabbed.rs` (tab order skip),
`src/wm/drawer.rs` (`effective_workspace_area` carve order), `src/wm/panel_dock.rs` (carve order test),
`src/wm/session.rs`, `src/wm/window_manage.rs` (`BackgroundSessionState.tray`), `src/wm/session_empty.rs`,
`src/wm/keyboard_focus.rs` (`KeyboardOwner::Tray`), `src/wm/drawer/preview.rs`, `src/wm/drawer/navigator.rs` (`_`
tag), `src/input/mouse_wm.rs` (badge click), `src/input/window_mode_tables.rs`, `src/ui/mod.rs` (+1 call),
`src/ui/renderer.rs`, `src/api/rpc.rs`, `src/api/rpc_dispatch.rs`, `src/api/rpc_window.rs` (`minimized` field),
`src/api/view_model.rs`, `src/api/mcp.rs`, `src/pane/completion.rs`, `src/command_registry.rs`,
`src/ui/help_catalog_data.rs`, config (`[tray]`), `docs/user-guide/03-window-manager-and-z-stack.md`.

## 6. Phases

Every phase: tests first; headless; `scripts/verify.sh` PASS; ARCH-R04; parity tests; classic goldens unchanged
(`[tray] enabled = false` under Legacy, empty tray carves nothing).

| Phase | Depends on | Scope | Files (first-touch) | Tests and exit criteria |
|---|---|---|---|---|
| **TR1** | none (runs now) | Tray model, minimize/restore for session windows with `RestoreHint` (tiled, tabbed, stacked, zoom), strip render TUI + GUI, `KeyboardOwner::Tray`, keys, item click, colon/RPC/MCP/CLI, `minimized` in listings, session save/restore + parking, empty-session rule, `[tray]` config, `:window shade`, badge click lowered to actions. | New `src/wm/tray/{mod,op,geometry,restore,persist}.rs`, `src/ui/tray_{ui,gui}.rs`, `src/input/tray_{keys,mouse}.rs`, `src/colon_command/parse_tray.rs`, `src/api/rpc_tray.rs`, `tests/tray_surfaces.rs`. Shared: see section 5 (all except `wm/mod.rs` field, `drawer/preview.rs`, `navigator.rs`). | Restore-hint table: minimize then restore returns the identical split tree / tab order / float rect (property test over random layouts of 1-6 windows); last-window minimize does not end the session under `on-empty end`; parity across mouse/key/colon/RPC/MCP; save/restore round trip; tray goldens TUI + GUI; Legacy byte-identical (badge = collapse). |
| **TR2** | TR1 | Badges (attention, agent state, new output), drawer `_` tag and preview integration, right-click menu, strip drag reorder, `MinimizeOthers`/`RestoreAll`, migration of old `minimized` geometry. | Shared `src/wm/drawer/preview.rs`, `navigator.rs`, `src/wm/attention.rs`. | Badge updates while minimized (headless agent state change); migration test with a fixture session file. |
| **TR3** | TR1; QT1 (quick terminal item); BW4 (above-layer items) | Other window kinds: `TrayTarget::QuickTerminal` hook used by QT3; `WorkspaceTray` for above-layer windows. Can land the quick terminal part without BW4. | Shared `src/wm/mod.rs` (+1 field), QT and BW modules call `TrayOp`. | Quick terminal minimize/restore keeps preset; above-layer item visible in every session. |
| **TR4** (optional) | TR1, DW2 | Drag a tray item onto a drawer session row (restore-and-move); utility side windows as tray items. | `src/wm/drawer/drag.rs`, `src/input/tray_mouse.rs`. | Drop rule test; parity with `:window move`. |

## 7. Verification hosts

| Phase | Linux on a remote Linux build host | macOS GUI checks on a Mac | Windows on a VM |
|---|---|---|---|
| TR1 | verify.sh, goldens, property test | GUI tray strip render, click, hover | build; console TUI tray keys |
| TR2 | verify.sh | badges in GUI | headless tests |
| TR3 | verify.sh | quick terminal and pinned browser items | headless tests |
| TR4 | verify.sh | drag in GUI | headless tests |

## 8. Collisions with other milestones

| Shared file | Other owner | Collision | Merge order / rule |
|---|---|---|---|
| `src/wm/drawer.rs` `effective_workspace_area` | BW3 (region pins), panel_dock | Carve order. | TR1 introduces the ordered carve list with an empty pins slot; BW3 fills it. TR1 before BW3. |
| `src/wm/window_manage.rs` `BackgroundSessionState`, `window_manage_bulk.rs` | QT1, BW2/BW3 | Parked per-session fields. | QT1 introduces `park_session_extras`; TR1 adds one field + one line. Order QT1 -> TR1 -> BW2. If TR1 is ready first, TR1 introduces the helper and QT1 rebases. |
| `src/wm/session.rs` | QT1, BW1 | `#[serde(default)]` fields. | Additive; order QT1 -> TR1 -> BW1. |
| `src/wm/z_stack.rs` `toggle_minimize_pane` | none planned | Rename to shade semantics. | TR1 only. |
| `src/wm/keyboard_focus.rs` `WINDOWS` array | QT (none: quick terminal uses `Focus::Quick`), BW (none), AV0 (`GroupView`) | Array length. | TR1 -> AV0. |
| `src/input/window_mode_tables.rs` | QT1 (presets incl. `_`), BW (`W O P A`), AV (`G`) | `_` is shared. | TR1 owns `_` = `TrayOp::Minimize { target: None }`; QT1 maps the focused-quick-terminal case inside `TrayOp::Minimize` (or, if QT1 lands first, QT1 binds `_` to `QuickOp::Minimize` and TR1 replaces the row with the generic action). |
| `src/colon_command/parse_window.rs` | BW2/BW3/BW4 (`float`, `pin`, `above`), DW2 (`--from`) | New `:window` verbs. | Separate verbs; rebase-only. Order TR1 -> BW2. |
| `src/ui/mod.rs` overlay pass | QT1, BW2/BW4 | Render order. | Z-order (bottom to top): tiled windows, float layer, above layer, tray strip, quick terminal, modals. One call each. |
| `src/wm/mod.rs`, `execute_wm.rs`, `action.rs`, `rpc.rs`, `mcp.rs`, `completion.rs` | all | See visualizer plan section 8. | One field, one arm, 1180-line rule. |

## 9. Risks

| Risk | Mitigation |
|---|---|
| Restore puts a window in the wrong place after other layout changes | Hint uses neighbour id + direction, falls back to splitting the focused window; property test. |
| Hidden agent needs attention unnoticed | Tray badges + existing attention notifier; minimized agents remain in AGENTS list and HUD. |
| Minimizing the last window ends the session | Explicit rule and test (3.4). |
| Classic goldens change | Tray disabled under Legacy; empty tray carves nothing. |
| Two "minimize" meanings confuse users | Tray minimize everywhere when enabled; the collapse is renamed "shade" and documented. |
| Many items overflow | Scroll markers; `:tray list`; digits restore 1-9. |

## 10. Owner decisions

1. **Tray default.** Recommended: enabled in modern profiles, disabled under Legacy/classic looks (keeps classic goldens
   and behaviour).
2. **Tray placement.** Recommended: bottom of the session workspace area, shown only when non-empty; `[tray] edge =
   "top"` and `always = true` available.
3. **Keep the old collapse as `:window shade`.** Recommended yes.
4. **Utility side windows in the tray.** Recommended later (TR4), not v1.

## As built: TR1

- Layout: minimized windows leave the split tree (sole root leaf stays as hidden anchor) and the z order (float geometry kept); `LeafSlot` (path, direction, ratio, side, anchor) restores the exact tree, falling back to the anchor leaf then to splitting the focused window. Property tests in `src/wm/tray/slot.rs`.
- Tray state lives in `WindowManageState.tray` (no `wm/mod.rs` field), parked in `BackgroundSessionState.tray`, carried in `SessionBundle.tray` (serde default).
- Session files store the full view (minimized windows put back) plus `tray = [{pane_id, seq}]`; load re-minimizes in order, so older builds show every window. Disabled tray on load shows all windows.
- Defaults relied on: tray on only for explicit modern appearance profiles (`[tray] enabled` unset), bottom edge, shown only when non-empty; the old collapse is `:window shade`; utility side windows not in the tray.
- Chips show the 1-based tray position (digits 1-9 restore by position). Not in TR1 (left to TR2): badges, right-click menu, drag reorder, `MinimizeOthers`/`RestoreAll`, old `minimized` geometry migration, drawer preview/navigator hooks. Keyboard/colon reorder (`:tray move`) is included.
- GUI: the TUI strip is painted by the GUI cell renderer; `tray_gui.rs` adds `chip_rects_px`/`draw_tray_vector` (not yet pushed as a texture by the renderer).
