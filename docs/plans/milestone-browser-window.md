# Milestone: the web browser as a distinct window - design and implementation plan

Status: IN PROGRESS (BW1 done, BW2-BW5 not started). Date: 2026-12-05. Phase prefix: `BW`.
Index: [`milestones-index.md`](milestones-index.md). Related: `.planning/phases/59-browser-and-video-canvas-spike/`
(`59-RESEARCH-SPIKE.md`, `59-ARCHITECTURE-ADR.md`, `59-01-PLAN.md`), user guide chapter 14.

Legend: MUST = gate for merge. SHOULD = default behaviour, configurable. DECISION = owner choice, recommendation in
section 10.

## 1. Goals and non-goals

Owner request: "make the web browser as a distinct window that can tile, tab, float or be pinned into a part of the
overall bilterm session (or above session)".

Goals:

1. **A browser window is a first-class window**, not an overlay on a terminal pane. It has its own window id, title
   (page title), drawer row, and can be closed, renamed, moved to another session, saved and restored.
2. **Tile, tab, stack** like any window, under the session's layout mode.
3. **Float one window** over a tiled session without switching the whole session to Stacked.
4. **Pin into a region** of the session (left/right/top/bottom strip with a size), so tiled windows lay out around it.
5. **Pin above the session**: the window stays visible across session switches (workspace-level), like the quick
   terminal does today.
6. Same behaviour in the in-process TUI, the GUI, the thin TUI client and the thin GUI client.

Non-goals (v1): CEF or OS WebView (the spike rejected WebView and left CEF optional); browser tabs *inside* one browser
window (use bilterm windows/tabs instead); downloads, file uploads, extensions, password managers; multiple browser
profiles; Windows CDP launch (today `cdp_launch.rs` is unix-only, so Windows keeps the synthetic backend until a
separate port).

## 2. Current state (what exists, what is missing)

| Need | Exists today | Gap |
|---|---|---|
| In-pane browser | `src/pane/browser_canvas/` : `BrowserOp` (`mod.rs:69`), `BrowserEngine` trait (:111), synthetic backend (:180), `BrowserCanvasState` (`state.rs`, `new_cdp_or_synthetic` :94, `poll_screencast_frame` :262), CDP (`cdp.rs`, `cdp_launch.rs` unix-only, `cdp_proto.rs`, `cdp_session.rs`, `cdp_input.rs`), nav bar `chrome_ui.rs`, `url_policy.rs`. Hooks `pane_hooks.rs:19` `open_browser_canvas`. | It is an optional field on a terminal pane: `CompositePane.browser_canvas` (`src/pane/mod.rs:191`), opened on the active or given pane (`execute_browser_inner`, `src/colon_command/execute_media.rs:55`). The terminal (and its shell) is still underneath. |
| Surfaces | `Action::Browser(BrowserOp)` (`src/action.rs:355`); `:browser open\|back\|forward\|reload\|stop\|focus\|zoom\|close`, alias `:bcanvas` (`src/command_registry.rs:40,359-366`); RPC `browser.open\|control\|state` (`src/api/rpc.rs:176-178`, `src/api/rpc_media.rs`); MCP `bilterm_browser` (`src/api/mcp.rs:108`); `Ctrl+Alt+B` toggle (`src/input/keymap_tables.rs:280`); keys `src/input/browser_keys.rs`. | No window-level verbs (open as window, float, pin). |
| External browser | `src/ext_browser.rs` (148): opens a URL in the system browser via the platform opener, 8 KiB cap. | Unchanged; remains `:web external`. |
| Non-terminal window precedent | Editor windows: `spawn_editor_pane` (`src/wm/editor_pane.rs:45`) splits and sets `CompositePane.editor`; saved as `SavedPaneState.editor` (`SavedEditor`, `src/wm/session.rs:24`) so no shell is spawned on restore. | Browser state is not saved at all (no `browser` in `session.rs` or `session_transfer.rs`). |
| Window kinds | None. Every window is a `CompositePane` (`WindowManager.panes`, `src/wm/mod.rs:224`). | Need an explicit, derived `WindowKind` for listings and rules. |
| Layout modes | `WorkspaceLayoutMode {Tiled, Stacked, Tabbed}` per session (`src/wm/mod.rs:179`; tabs `src/wm/tabbed.rs`); stacked geometry `ZStack` + `FloatingWindowGeometry` (`src/wm/z_stack.rs:54,78`). Window grip drag `DropZoneKind::Float` switches the *whole session* to Stacked (`src/wm/window_drag.rs:198-204`). | Per-window float in a tiled session does not exist. |
| Region strips | `panel_dock.rs`: `:arrange` docks utility panels (`DockPanel` :17) into a right/bottom strip; `subtract_docked_panels` (:159) called from `effective_workspace_area` (`src/wm/drawer.rs:464`). | Only fixed utility panels, not windows. |
| Above-session layer | Only the quick terminal (`QuickTerminal`, one field on the WM, not in `BackgroundSessionState` (`src/wm/window_manage.rs:133`)). | No general workspace-level window layer. |
| Thin client pixels | Host ships browser/video frames as surfaces: `media_candidates` (`src/wm/host_surfaces.rs:135`), `fit_rgba`; protocol `MsgType::Surfaces` (`src/attach/frame.rs:81`); thin TUI paints with Kitty graphics (`src/thin/surfaces.rs`), thin GUI via `src/thin/gui_paint.rs`. | `tui_media_gfx::has_blocking_overlay` suppresses all surfaces while any modal, drawer, floating panel or stacked layout is up (`host_surfaces.rs:8`). A floating or pinned-above browser would never show pixels in the thin client. |

## 3. Design

### 3.1 Window kind

`WindowKind { Terminal, Editor, Browser, Video }`, *derived* (`CompositePane::window_kind()`), never stored separately:
`Browser` = the pane was created as a browser window (`browser_window: bool` set by the constructor, plus
`browser_canvas.is_some()`). A terminal pane with an overlay browser (today's `:browser open`) stays `Terminal`; the old
overlay keeps working unchanged.

A browser window:

- has **no PTY** (DECISION 1). It is built with a new constructor `CompositePane::new_content(id, title, rows, cols)`
  that has a VT model but no child process, the same way headless panes exist for tests. Its floating prompt is hidden;
  keys go to the browser (`browser_keys.rs`); `:` still opens the colon prompt.
- shows the nav bar (`chrome_ui.rs`) as its first row and the viewport below; the window title is the page title
  (sanitised) with the host name.
- appears in the drawer as a window row with a `WEB` tag; in `pane.list` / `window.list` with `"kind": "browser"`.
- is closed through `WindowManager::remove_pane(id)` (ARCH-R02), which drops the CDP session.

### 3.2 Tile, tab, stack

Nothing new: the browser window is a pane, so `Tiled`, `Tabbed` and `Stacked` already place it. The CDP viewport is
resized on every rect change (existing `geometry.rs` path).

### 3.3 Float one window over a tiled session (`float layer`)

New per-session state `float_layer: Vec<PaneId>` (ordered, top last) with geometry reused from
`ZStack::geometries` (`FloatingWindowGeometry`). A floated window is removed from the split tree (`SplitTree` leaf
removed, remembered position kept for "unfloat") and drawn above the tiled windows in the order of the float layer.

- Action: `WindowManageOp::Float { window_id, on: Option<bool> }` (toggle when `None`) and
  `WindowManageOp::Unfloat` sugar. Colon `:window float [<id>] [on|off]`.
- Grip drag: `DropZoneKind::Float` floats *only the dragged window* when `[windows] float_mode = "window"`; the current
  "switch session to Stacked" stays the default under the Legacy key profile (DECISION 2) so classic goldens and
  behaviour do not change.
- Saved in `SavedWorkspaceSession` as `float_layer: Vec<PaneId>` (`#[serde(default, skip_serializing_if =
  "Vec::is_empty")]`), parked in `BackgroundSessionState`.
- This is generic: any window can float. The quick terminal's `float` preset (milestone 3) does *not* use it (the quick
  terminal is not a session window); the minimize tray (milestone 4) restores a floated window back into the float layer.

### 3.4 Pin into a region of the session

`WindowManageOp::PinRegion { window_id, edge: Left|Right|Top|Bottom, size: Pct(u8)|Cells(u16) }` and
`WindowManageOp::Unpin { window_id }`. A region-pinned window is removed from the split tree and given a strip carved
from the session area *before* the split tree is laid out, the same way `subtract_docked_panels` carves utility panels.

Order of carving (single function `effective_workspace_area`, `src/wm/drawer.rs:464`): drawer -> tray strip
(milestone 4) -> region pins (this milestone) -> docked utility panels (`panel_dock`). One pinned window per edge in v1;
a second pin on the same edge replaces (the old one returns to the tiles). Saved per session as
`region_pins: BTreeMap<edge, (PaneId, size)>`.

### 3.5 Pin above the session (workspace layer)

`WindowManageOp::PinAbove { window_id, anchor }` / `UnpinAbove { window_id, into_session: Option<String> }`.

- The pane moves from the session's `panes` into a workspace-level `above_layer: BTreeMap<PaneId, AboveWindow>` on the
  WM (not in `BackgroundSessionState`), with an anchor rect (float, or one of the region edges of the *workspace*).
  It stays visible and live across session switches and is drawn above session windows and below modals, in the same
  pass as the quick terminal (`src/ui/mod.rs:790-816`), quick terminal on top.
- Pane ids are WM-global (one id space), so no remap is needed.
- Unpin returns it to the active session (or `into_session`), floated.
- Drawer: a `Pinned` group row above the sessions lists above-layer windows. Dropping one on a session row unpins it into
  that session (research doc DW2 rule).
- Persistence: workspace-level file `<state dir>/pinned.toml` (`secure_fs::write_private_file_atomic`, 0600) with
  `{kind: browser, url, anchor}` per window; restored on startup. Not in any session TOML.
- Session transfer (`session_transfer.rs`) never carries above-layer windows; a transfer of all sessions leaves them on
  the source host and they are listed in the transfer result as `kept_above` (DECISION 4).

### 3.6 Pixels in the thin client and GUI

Replace the all-or-nothing `has_blocking_overlay` rule with an occlusion rule for browser/video candidates: a surface is
shipped when its rect is not covered by a modal, the drawer or a floating panel; partially covered surfaces are clipped to
the largest uncovered rectangle (or dropped when that is under 50%). Float-layer and above-layer browser windows are
candidates like tiled ones. In-process GUI already composites textures per pane (`src/ui/media_canvas_gui.rs`) and
gains z-order awareness for the float and above layers.

### 3.7 URL safety

The window uses the existing `url_policy.rs`; `browser.window` RPC/MCP opens are subject to the same policy and to
`[browser]` config. No new network capability: a browser window runs the same out-of-process Chromium.

## 4. Surfaces (UNI-R01)

| Capability | Mouse | Keys | Colon | RPC / ctl | MCP | CLI |
|---|---|---|---|---|---|---|
| Open browser window | menu "Window > New browser window", drawer `+` menu | Window mode `W` (index chord table) | `:browser window [url] [--float\|--pin <edge>\|--above]` | `browser.window {url, place}` | `bilterm_browser` action `window` | `bilterm ctl browser.window` |
| Navigate | nav bar | `browser_keys.rs` | `:browser open\|back\|...` (target = window id) | `browser.control` | `bilterm_browser` | `bilterm ctl` |
| Float / unfloat | grip drag to float zone; title menu | Window mode `O` | `:window float [<id>] [on\|off]` | `window.float` | `bilterm_window_manage` action `float` | `bilterm ctl window.float` |
| Pin to region | grip drag to an edge zone; title menu | Window mode `P` then edge `h/j/k/l` | `:window pin <edge> [size] [<id>]`, `:window unpin` | `window.pin` | `bilterm_window_manage` action `pin` | `bilterm ctl window.pin` |
| Pin above session | title menu "Pin above sessions" | Window mode `A` | `:window above [on\|off] [<id>]` | `window.above` | `bilterm_window_manage` action `above` | `bilterm ctl window.above` |
| List | drawer rows | - | `:window list` (kind column) | `window.list` / `pane.list` `kind` field | `bilterm_window_manage` list | `bilterm ctl window.list` |

MCP tool count stays 35: new actions on existing tools only.

## 5. Files

New: `src/wm/browser_window.rs` (constructor, `WindowKind`, open/close, save/restore of URL), `src/wm/float_layer.rs`
(BW2), `src/wm/region_pin.rs` (BW3), `src/wm/above_layer.rs` + `src/wm/above_layer_persist.rs` (BW4),
`src/ui/float_layer_ui.rs` (render order for float and above layers), `tests/browser_window_*.rs`.

Shared: `src/pane/mod.rs` (1158 lines: only the `new_content` constructor, preferably in a new
`src/pane/content_pane.rs`; at most +5 lines in `mod.rs`), `src/pane/browser_canvas/{mod,state}.rs`,
`src/wm/window_manage.rs` (new `WindowManageOp` variants; parking of `float_layer`/`region_pins`),
`src/wm/window_manage_bulk.rs` (`switch_to_session_preserving_panes` skips the above layer), `src/wm/session.rs`
(`SavedPaneState.browser`, `SavedWorkspaceSession.float_layer`, `region_pins`), `src/wm/drawer.rs`
(`effective_workspace_area` order, `Pinned` row), `src/wm/drawer/navigator.rs`, `src/wm/window_drag.rs`
(`DropZoneKind` edge zones), `src/wm/mod.rs` (+1 field `above_layer`), `src/wm/host_surfaces.rs`,
`src/ui/tui_media_gfx.rs` (`has_blocking_overlay`), `src/ui/media_canvas_gui.rs`, `src/ui/mod.rs`,
`src/colon_command/parse_window.rs`, `src/colon_command/execute_media.rs`, `src/api/rpc_window.rs`,
`src/api/rpc_media.rs`, `src/api/rpc.rs`, `src/api/mcp.rs` (actions), `src/input/window_mode_tables.rs`,
`src/pane/completion.rs`, `src/command_registry.rs`, `docs/user-guide/14-browser-canvas.md`,
`docs/user-guide/03-window-manager-and-z-stack.md`.

## 6. Phases

Every phase: tests first; headless; `scripts/verify.sh` PASS; ARCH-R04; parity tests; classic goldens unchanged.

| Phase | Scope | Files (first-touch) | Tests and exit criteria |
|---|---|---|---|
| **BW1** (done) | Browser window as a pane: `new_content` constructor (no PTY), `WindowKind` + `kind` in `pane.list`/`window.list`, `:browser window [url]`, `browser.window` RPC, MCP `bilterm_browser` action `window`, Window mode `W`, drawer `WEB` tag, page-title window title, close via `remove_pane`, save/restore URL (`SavedPaneState.browser: Option<SavedBrowser{url}>`). Tiles/tabs/stacks with existing layouts. Synthetic backend in tests. | New `src/wm/browser_window.rs`, `src/pane/content_pane.rs`, `tests/browser_window_surfaces.rs`. Shared `src/pane/mod.rs` (+mod line), `src/wm/session.rs`, `src/colon_command/execute_media.rs`, `src/api/rpc_media.rs`, `src/api/rpc.rs`, `src/api/mcp.rs`, `src/input/window_mode_tables.rs`, `src/wm/drawer/navigator.rs`, `src/pane/completion.rs`, `src/command_registry.rs`. | Open/close/restore round trip; no PTY child spawned (assert no pid); `kind` in listings; parity across key/colon/RPC/MCP; tiled + tabbed goldens with a synthetic frame; old overlay `:browser open` unchanged (regression test). |
| **BW2** | Per-window float layer (3.3) + occlusion-aware surfaces (3.6). `[windows] float_mode`. | New `src/wm/float_layer.rs`, `src/ui/float_layer_ui.rs`. Shared `window_manage.rs`, `window_drag.rs`, `session.rs`, `host_surfaces.rs`, `tui_media_gfx.rs`, `media_canvas_gui.rs`, `ui/mod.rs`, `parse_window.rs`, `rpc_window.rs`. | Float/unfloat restores the leaf position; saved/parked; drag plan test under both `float_mode`s; surface occlusion table test; thin client golden of a floated browser (surfaces present). |
| **BW3** | Region pins (3.4). | New `src/wm/region_pin.rs`. Shared `drawer.rs` (`effective_workspace_area`), `panel_dock.rs` (carve order), `window_drag.rs` (edge zones), `session.rs`. | Carve-order test (drawer, tray, pins, dock); one pin per edge; unpin returns to tiles; saved per session. |
| **BW4** | Above-session layer (3.5) with `pinned.toml`, drawer `Pinned` row, drop-on-session unpin. | New `src/wm/above_layer.rs`, `above_layer_persist.rs`. Shared `wm/mod.rs` (+1 field), `window_manage_bulk.rs`, `drawer.rs`, `drawer/navigator.rs`, `drawer/drag.rs`, `ui/mod.rs`, `session_transfer.rs` (skip + `kept_above`). | Survives session switch/park/restore; persisted 0600; not in session TOML; transfer leaves it; drop-to-unpin parity. |
| **BW5** | Windows/macOS polish: synthetic fallback message on Windows, CDP discovery paths on macOS, GUI z-order of textures for float/above layers. | `src/pane/browser_canvas/cdp.rs`, `src/ui/media_canvas_gui.rs`. | Mac GUI check; Windows VM build + synthetic window. |

### BW1 as built (done)

- `src/pane/content_pane.rs`: `CompositePane::new_content` (headless pane, no PTY), derived
  `WindowKind {Terminal, Editor, Browser}` (`window_kind()`, `as_str()`, `drawer_tag()`),
  `make_browser_window`, `content_focused` (prompt hidden while the page has the keyboard),
  sanitised page-title window titles (`"<page> - <host>"`, 80 chars, renamed windows keep their name).
  `src/pane/mod.rs` +5 lines (mod, re-export, `browser_window` field + init, `is_prompt_visible`).
- `src/wm/browser_window.rs`: `spawn_browser_window` (URL policy checked before the split; refused
  URL opens nothing), `apply_browser_window_op` (status + command data), `close_browser_window`
  (focus + `close_focused_pane` -> `remove_pane`), `SavedBrowser {url}`, save/restore, tick-time
  title sync, and a reaper that closes a browser window whose canvas was dropped by the nav-bar
  `[x]` (a window that cannot close gets `about:blank` so it never loops).
- `BrowserOp::Window { url }` (no new `Action` variant). `:browser window [url]` (aliases `win`, `new`;
  also `:bcanvas`), Window mode `W`, RPC `browser.window {url}` via `apply_with_policy`, MCP
  `bilterm_browser` action `window`, CLI `bilterm ctl browser.window`. Palette entry + completion.
- `:browser close` / `Ctrl+Alt+B` toggle on a browser window closes the window.
- `kind` field in `window.list` and `pane.list`; drawer `WEB` tag (classic mode badge, navigator title
  prefix); auto agent name kind `web`; `pane.send` / `agent.prompt` refuse browser windows.
- Session: `SavedPaneState.browser` (`#[serde(default, skip_serializing_if)]`, format version unchanged);
  no scrollback saved for non-terminal windows; restore builds a PTY-less pane; a saved URL the policy
  now refuses restores on `about:blank` with the reason. Session transfer already refuses PTY-less
  windows (`can_transfer`).
- Deviations: `WindowKind::Video` not added (no video window yet; add with it). Menu item
  "Window > New browser window" and drawer `+` menu deferred (not in the BW1 scope row).
- Tests: `tests/browser_window_surfaces.rs` (round trip, no PTY, kinds, parity, close paths, overlay
  regression, drawer tag, tiled + tabbed snapshots with the synthetic frame), unit tests in
  `content_pane.rs`.

BW1 can start now (no dependency). BW2 is a prerequisite for the quick terminal `float` preset only if the owner wants
one float implementation (DECISION 5; recommended no, they stay separate).

## 7. Verification hosts

| Phase | Linux on a remote Linux build host | macOS GUI checks on a Mac | Windows on a VM |
|---|---|---|---|
| BW1 | verify.sh; CDP smoke with a real Chromium if present (skips cleanly) | GUI open/tile/tab of a browser window | build; synthetic backend window |
| BW2 | verify.sh; thin client surfaces test | floating browser texture z-order | build; float without pixels |
| BW3 | verify.sh | GUI pin edges | headless tests |
| BW4 | verify.sh | GUI above-layer across session switch | headless tests |
| BW5 | - | CDP discovery, GUI | synthetic path, message |

## 8. Collisions with other milestones

| Shared file | Other owner | Collision | Merge order / rule |
|---|---|---|---|
| `src/wm/drawer.rs` `effective_workspace_area` | TR (tray strip), panel_dock | Carve order of strips. | TR1 lands first and introduces the ordered carve list (`drawer -> tray -> [pins] -> dock`) with an empty pins slot; BW3 fills it. |
| `src/wm/session.rs` (895) `SavedWorkspaceSession`/`SavedPaneState` | TR (tray items), QT (quick terminal state) | All add `#[serde(default)]` fields to the same structs. | Additive and order-independent; each adds fields at the end with a `format_version` unchanged (default fields are backward compatible). Rebase conflicts only. Merge order QT1 -> TR1 -> BW1. |
| `src/wm/window_manage.rs` (856) `WindowManageOp` | TR (`Minimize`/`Restore`), research DW2 (`Move.from_session`) | Same enum and `apply` match. | TR adds its own `TrayOp` instead of `WindowManageOp` variants (see tray plan), so only BW and DW2 touch this enum; order BW2 -> DW2. |
| `src/wm/window_drag.rs` `DropZoneKind` | AV3 (group zones), DW1, TR (drop on tray) | New variants. | Separate variants; order TR2 -> BW2 -> BW3 -> AV3. |
| `src/ui/mod.rs` (1012) overlay pass at 790-816 | QT (presets, float), TR (tray row) | All render near the quick terminal block. | Each adds one call into its own `src/ui/*_ui.rs`; order QT1 -> TR1 -> BW2. Final z-order (bottom to top): tiled windows, float layer, above layer, tray strip, quick terminal, modals. |
| `src/wm/host_surfaces.rs`, `src/ui/tui_media_gfx.rs` | none | - | BW2 only. |
| `src/wm/mod.rs`, `execute_wm.rs`, `keyboard_focus.rs`, `action.rs` | all | See visualizer plan section 8 (one field, one arm, 1180-line rule). | Same rules. |
| `src/input/window_mode_tables.rs` | QT (sizing keys), TR (`_`, `+`, `T`) | Window mode key allocation. | Fixed by the index chord table. |

## 9. Risks

| Risk | Mitigation |
|---|---|
| A content pane without a PTY breaks code that assumes every pane has a child | Grep audit in BW1 of `pty`, `child_pid`, `write_input` call sites; `new_content` returns an inert writer; tests for `pane.send` refusing browser windows ("not a terminal"). |
| CDP process leaks when a window closes or a session is parked/transferred | Close path through `remove_pane`; parked windows keep the CDP session (as today); transfer refuses to move browser windows across hosts in v1 (listed in result). |
| Above-layer window hides content in every session | Minimize to tray (milestone 4), toggle visibility `:window above hide`. |
| Thin client bandwidth with several visible browsers | Existing `SurfaceLimits::GUI` caps; only visible, uncovered surfaces are sent. |
| Float layer changes default behaviour | Gated by `[windows] float_mode`, Legacy keeps session-wide Stacked. |

## 10. Owner decisions

1. **Browser window has no PTY.** Recommended yes (no hidden shell to leak or to receive stray keys).
2. **Float mode default.** Recommended: `float_mode = "window"` in modern profiles, `"session"` (today) under Legacy.
3. **Above-session layer is per workspace (host), not per user across hosts.** Recommended yes.
4. **Session transfer leaves above-layer windows behind.** Recommended yes, reported as `kept_above`.
5. **Separate float implementations for session windows and the quick terminal.** Recommended yes (the quick terminal is
   not a session window).
6. **Keep the old in-pane overlay `:browser open`.** Recommended yes; the window is additive.
