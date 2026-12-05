# GUI thin client: spike report (thin-client plan PR 11, spike half)

Status: spike done; the owner accepted all six recommendations in section 7 ("I accept all six for PR11 spike #252"). Port in progress: 11a (`GuiFontPrefs`), 11b (GUI session on a shared session core), 11c (per-surface compose) and 11d (pixel sidebands) done; 11b defers the live host-upgrade prompt in the GUI (it shows the plain skew notice) and the macOS window (11f). 11e (Linux/X11 window) and 11f (macOS CoreText window) done; 11f awaits manual GUI QA on macOS. 11g done except the default flip (opt-in config `gui_ui_mode`, docs, CHANGELOG); the flip waits for the soak and owner approval.
Source plan: [`thin-client-ui.md`](thin-client-ui.md) (option table 2.3, row 11, open question 4).

## 1. Question

Can a GUI window attached to host `main` as `ClientKind::Gui` paint from the host's composed cell
stream plus `HostMsg::Surfaces` (option A, cell-only fidelity), with acceptable fidelity and
latency? Or does the GUI need the richer per-pane layout/model protocol (option B)?

## 2. What was built (branch `spike/gui-thin-client`)

| Piece | File | What it does |
|---|---|---|
| Paint prep (pure, all platforms) | `src/thin/gui_paint.rs` | `Screen` (composed grid) -> `GuiFrameSurface` (bg quads, underline quads, glyph runs) with the in-process GUI's cell rule; `GuiSurfaces` caches `Surfaces` pixels per `(id, rev)` and emits `GuiImageTexture`s at cell rect x cell px. Malformed surface frames are refused whole (same validation as the TUI `SurfaceView`). |
| Headless frame tests | `src/thin/gui_paint_tests.rs` | Host messages are encoded and decoded through the real wire framing, then painted. Covers snapshot and delta, styles (bold, reverse, underline, palette defaults), wide-glyph tails, surfaces (place, move as metadata only, rev without pixels, malformed, removal, rasterized pixels). Also a parity test against the in-process GUI renderer and an `#[ignore]` measurement test. |
| Prototype window | `src/ui/gui_font/linux_x11/thin_x11.rs` | The existing X11 window and Xft canvas, fed by the link instead of a local `WindowManager`. Keys and mouse go through `thin::translate` as wire `Event`s. Resize sends `Event::Resize` with pixel size. Title comes from the frame. With `BILTERM_GUI_SPIKE_STATS=1` it prints paint cost and key-to-painted latency on exit. |
| Entry | `src/thin/gui.rs`, `src/main.rs` | Hidden `bilterm --thin-gui` (Unix; windows on Linux/X11 and macOS/CoreText). It finds or starts host `main` (`connect_local`) and offers `compose` + `surfaces`. `ClientInfo.surface = gui`. The link task runs on tokio and the window runs on a blocking thread (on macOS the window keeps the main thread for AppKit and the link task runs on the tokio workers). They talk over two channels. |
| Handshake | `src/attach/client/link.rs` | `Hello.client_kind` is `Gui` when `ClientInfo.surface` is `gui` (was always `Tui`). |

Not in the spike: reconnect, clipboard (OSC 52 to the native clipboard), image paste upload,
URL opening, bell, notices, macOS and Windows windows, font zoom. The prototype exits on link loss.

Run it (isolated, never touches the real host):

```sh
export BILTERM_RUNTIME_DIR=/datanapps/bgui-run/rt HOME=/datanapps/bgui-run/home
BILTERM_GUI_SPIKE_STATS=1 bilterm --thin-gui      # DISPLAY must point at an X server (Xvfb works)
bilterm daemon stop main                          # host says Bye{host_shutdown}; the window closes and prints stats
```

The runtime dir path must stay short: the attach socket path has a 103-byte limit.

## 3. Findings

1. **Cell fidelity is identical to the in-process GUI's cell layer.** The host composes with the
   same `WorkspaceWidget` the in-process GUI renders into its cell buffer. The test
   `composed_cells_match_the_in_process_gui_cell_layer` compares a two-pane, coloured, wide-glyph
   workspace at 100x30. All 2036 of 2036 glyph runs match (text and position). Chrome, modals,
   drawer, HUD and status bar all arrive as cells, exactly as the in-process GUI draws them. The
   in-process GUI has no native chrome today, so option A loses no native widgets.
2. **The prototype works end to end against a real host** (Xvfb + xdotool; window screenshot
   checked by hand). Typing, a command's output, the command bar and the status line all paint
   correctly. Two visible differences come from the host composing for a TUI: the status bar shows
   the `[TUI]` surface badge, and `SCRL:SMOOTH` has no visible effect (see 4.2).
3. **The real loss is the GUI-only pixel layer on top of the cells**, not the cells. The
   in-process `GuiWorkspaceRenderer` adds several things after the cell pass, and the composed
   stream does not carry them (listed in section 4).
4. **Some host-side state is per-surface, but the host composes one shared frame.** The `[TUI]`
   badge, `gui_surface`-dependent texts ("applies in the GUI only"), and Private Use Area glyph
   sanitizing (`sanitize_tui_pua_buffer`) are host `WindowManager` state. They are not
   per-client. A GUI and a TUI client attached at the same time need either two composes (one per
   surface kind) or neutral output.
5. **The GUI canvases read their font settings from a `WindowManager`** (`X11GuiCanvas::new`,
   `sync_font(&wm)`; GDI and CoreText do the same). The spike worked around this with a private
   headless WM. Done in 11a: the canvases take `GuiFontPrefs` (`src/ui/gui_font/prefs.rs`).
6. **Windows is blocked by transport, not by rendering.** The thin client is Unix-only (no named
   pipes yet). Windows is where a desktop launch defaults to the GUI, so a GUI thin client on
   Windows depends on the "later" Windows named-pipe transport item.

## 4. What option A loses or degrades, and what each costs to recover

S = 1-2 days, M = 3-5 days, L = 1-2 weeks.

| # | Feature | In-process GUI today | Under option A (spike) | Recovery | Cost |
|---|---|---|---|---|---|
| 4.1 | Native chrome | None: chrome, menus, modals and drawer are cells (same widget tree). The window title is native. | Same. Title arrives in the frame body. | Nothing to recover. Truly native menus/tabs would be option B work and are not planned. | 0 |
| 4.2 | Smooth (sub-cell) scroll | `subcell_offset_px` shifts pane rows by pixels | Lost: rows jump by whole cells | Send a per-pane `(rect, y_offset_px)` hint list in a small sideband message (rects are already known to the host). The client offsets those cell rows. | S-M |
| 4.3 | Per-pane and per-panel font scale | Scaled panes/panels drawn at their own cell size (drawer, MCP, agents, traffic, clipboard) | Lost: host composes in `tui_cell_grid_mode` at 100% | Host composes each scaled region as its own sub-grid, and the client draws it at the scaled cell size (a "scaled region" sideband). Or drop the feature for thin GUI. | M-L |
| 4.4 | Pixel mouse | `set_mouse_pixel_hint` is recorded, but nothing reads it | Cell-granular mouse (`Event::Mouse` col/row) | Nothing is lost today. If a future feature needs pixels, add optional `px_x/px_y` to `Event::Mouse` (additive wire field). | 0 (S later) |
| 4.5 | Kitty/Sixel images, browser/video canvases | Full-res textures | Kept via `Surfaces`, drawn as GPU textures (tested). Media is capped to 1 MiB/surface and 100 ms per change. Any overlay hides all pixels (PR 9 rule). | Per-cell occlusion instead of hide-all (host sends the overlay rects, client clips). | S-M |
| 4.6 | Canvas scenes and Tektronix | `PixelCanvasBuffer::render_pane_scene` at the GUI's cell px | Lost: shown as cells | Host renders the scene to RGBA at the client's `cell_px` (already in `ClientInfo`) and adds it to `Surfaces`. This needs per-client-size surfaces (one per distinct cell px). | M |
| 4.7 | Agents graph, Navigator icons | `agents_gui` textures | Lost: cell fallback (the TUI look) | Same route as 4.6: render on the host, send as `Surfaces` items. | M |
| 4.8 | Font family, size, zoom (Ctrl+wheel, `:font`) | Host-side config + canvas | Font is client-owned (client config). Ctrl+wheel and `:font` act on the host WM and have no effect on the client. | Handle font zoom locally in the client, then send `Resize` + `ClientInfo`. `:font` needs a small host-to-client notice ("set client font"). Per-pane font family is lost (one font per window). | S (zoom), S (`:font`), per-pane family: drop |
| 4.9 | Font fallback, geometric/PUA glyphs | Xft/GDI/CoreText fallback plus geometric box drawing | Fallback works (client canvas). PUA glyphs arrive replaced by `sanitize_tui_pua_buffer` unless the glyph pack is Nerd Font. | Per-surface compose (see 3.4) skips the sanitize for GUI clients. | S (with 4.12) |
| 4.10 | IME | None: X11 uses `XLookupString` without XIM; same on the other canvases | Same. `Event::Key.text` already carries composed text. | Equal to today. Native preedit would need the cursor cell, which the frame does not carry (the caret is painted into the cells). `ComposedCursor` is reserved for this. | M (new work either way) |
| 4.11 | Clipboard | Host clipboard (same process) | Spike: not wired. Host `ClipboardSet` arrives; the TUI client writes OSC 52. | GUI client writes the native clipboard (reuse `clipboard_image`/shell-out code), reuses `imgup` for image paste and `OpenUrl` handling. All of it exists for the TUI client. | S |
| 4.12 | Surface-specific host output (`[TUI]` badge, GUI-only hints, key-name rendering) | Host WM is the GUI | Shows TUI variants | Host composes once per distinct surface kind among attached clients (`ClientInfo.surface`), at most 2 composes. Keys already resolve per client (`KeyEnv`). | S-M |
| 4.13 | DPI / monitor changes | GDI per-monitor DPI, cell px re-measured | Client-owned: re-measure, then `Resize` + `ClientInfo` | Nothing extra (the wire already has `px_w/px_h` and `cell_px`). | 0 |
| 4.14 | CRT scanlines, theme background | From config | From client config (`GuiDefaults`, `crt_scanlines`) | Read the same keys from the client config. | 0-S |

## 5. Measurements

Headless numbers come from `gui_thin_spike_measure` (release build, this machine, one run, medians).
The workspace has two panes of coloured `ls`-like output with wide glyphs. Cell size is 9x18 px.
"1-row delta" is one typed character. "full change" is a cleared and repainted page in one pane.

| Size (cols x rows) | Snapshot bytes | 1-row delta bytes | Full-change delta bytes | Host compose + encode | Client decode + apply | Client paint prep | Test software raster | In-process GUI render (for comparison) | Quads / glyphs |
|---|---|---|---|---|---|---|---|---|---|
| 80x24 | 14,126 | 323 | 9,282 | 0.23 ms | 0.38 ms | 0.06 ms | 0.21 ms | 0.20 ms | 1920 / 964 |
| 200x60 | 84,118 | 443 | 51,652 | 1.18 ms | 2.54 ms | 0.33 ms | 1.33 ms | 1.14 ms | 12000 / 4536 |
| 500x200 (max) | 757,983 | 746 | 412,360 | 12.6 ms | 42.7 ms | 2.65 ms | 38.6 ms | 10.5 ms | 100000 / 15460 |

A 512x512 RGBA surface is 1,398,265 bytes on the wire and takes 1.7 ms to decode and apply. It is
sent once per `(id, rev)`; moves are metadata only.

Reading: at common sizes, the whole thin pipeline (host compose + client decode + prep) costs
about 0.7 ms at 80x24 and 4 ms at 200x60. The in-process render costs 0.2 ms and 1.1 ms. The
dominant client cost is JSON decode of a full snapshot (`serde_json` into `WireRun`s). Deltas are
far smaller, because only changed rows travel. At the 500x200 maximum, a full snapshot decode
(43 ms) is above one 60 Hz frame. That happens only on attach, resize or resync, not while
typing. If it matters, the fix is a binary row encoding in the port (wire v3, not needed for v1).

The cell layer's cost moves from the GUI process to the host. Host compose+encode replaces the
in-process `render_workspace_with_cell_size` (which also renders the cell buffer), and the client
adds decode+apply plus paint prep. Software raster is the test rasterizer (`rasterize_rgba`), not
the Xft canvas. The real canvas cost is in the live numbers below.

Live prototype (Xvfb, release binary, real host `main`, xdotool typing about 7 keys/s):

| Run | Frames | Paint (prep + Xft present) p50 / p95 | Key to painted p50 / p95 (n) |
|---|---|---|---|
| 1 | 80 | 1.40 ms / 3.09 ms | 22.3 ms / 29.9 ms (74) |
| 2 | 80 | 1.39 ms / 2.53 ms | 14.1 ms / 26.6 ms (74) |

"Key to painted" runs from the window receiving the X key event to the first frame painted after
it. It includes the wire hop to the host, the host input path, the PTY write, bash's echo, VT
parse, host compose (paced by the host tick), the wire hop back, and the client's 4 ms poll. That
is inside the usual 1-2 frame budget, and the same path as the shipped TUI thin client. The
in-process GUI was not instrumented for the same number. Its loop sleeps 16 ms per iteration, so
its floor is no better.

Bandwidth: the wire is JSON with run-length cells (`WireRun`). A 1-row delta is a few hundred
bytes, so typing is cheap. Full-screen changes cost about 0.5-1 KB per changed row at typical
widths. The local socket handles this easily. Over `--remote` (ssh) a GUI client costs the same as
the TUI client, because the frames are identical. Pixel surfaces dominate: a 512x512 RGBA
image is about 1.4 MB of base64 once per `(id, rev)`. The PR 9 budgets (2 MiB/frame, 8 MiB/s)
apply unchanged.

## 6. Recommendation

**Hybrid, built on option A: composed cell stream + `Surfaces`, plus three small additive sidebands. No option B.**

- The cells are the same widget output the in-process GUI draws, so fidelity is identical for
  everything that is cells (chrome included). Option B would re-implement `src/ui/*` against a
  model, the cost the plan already called "large". It would also buy native chrome, which the
  GUI does not have today.
- The losses are all in the GUI-only pixel layer, and each one maps to a small, additive message
  that fits the PR 9 sideband pattern: smooth-scroll offsets (4.2), host-rendered pixel scenes as
  `Surfaces` at the client's cell px (4.6, 4.7), overlay rects for occlusion (4.5). Per-surface
  compose (4.12) fixes the TUI-flavoured output.
- Accept as degraded in v1: per-pane/per-panel font scale (4.3) and per-pane font family (4.8).
- Latency adds one local socket round trip plus host compose. It is the same path the TUI thin
  client already ships with as the Unix default.

## 7. Decisions for the owner before the port (ACCEPTED: all six as recommended)

Accepted: 1 hybrid on A; 2 drop per-pane/per-panel font scale for v1; 3 compose once per surface kind; 4 font zoom client-local; 5 Linux, then macOS, then Windows after the named-pipe transport; 6 GUI default flips only after an opt-in soak, `--in-process` kept two releases.


1. **Option A hybrid (recommended) vs option B.** Choosing A closes open question 4 of the plan.
2. **Per-pane/per-panel font scale in thin GUI**: drop for v1 (recommended), or fund the
   scaled-region sideband (M-L)?
3. **Mixed TUI + GUI clients on one host**: compose once per surface kind (recommended, at most 2
   composes per tick), or one neutral frame for everyone?
4. **Font zoom ownership**: client-local (recommended; `:font` becomes a host-to-client notice),
   or keep host-owned and have the host send font metadata in the frame?
5. **Platform order**: Linux/X11 first, then macOS (CoreText canvas), with Windows after the
   named-pipe transport (recommended)? Or must Windows ship with the port, which pulls the
   transport PR in front?
6. **Default flip**: a GUI launch (`-G`, desktop launch) becomes the thin GUI only after a soak
   with `--thin-gui` opt-in, with `--in-process` as the fallback for two releases (mirrors PR
   5 -> 10)?

## 8. Port plan (after the decisions)

Each step is one PR. Estimates assume option A hybrid and the recommended answers above.

| PR | Scope | Tests | Size |
|---|---|---|---|
| 11a (DONE, #255) | `GuiFontPrefs` (from client config): `X11GuiCanvas`, `Win32GuiCanvas` and the CoreText canvas take prefs instead of `&WindowManager`. In-process callers build prefs from `wm.config()` plus the active pane font. Removes the spike's headless-WM hack. | Existing GUI tests, font sync unit tests | M (3 d) |
| 11b (DONE) | `src/thin/gui/` session: reconnect/backoff, notices overlay, bell, title, clipboard to native, `imgup` image paste, `OpenUrl` with gesture window, ping. Shares `thin::session` logic by splitting it into a terminal-agnostic core. | Unit tests with a fake window sink; reuse `session` tests | M-L (4-5 d) |
| 11c (DONE) | Host per-surface compose: compose once per distinct `ClientInfo.surface` and route frames by surface. Skip PUA sanitize and show the GUI badge for GUI clients. | `attach::sideband_route_tests`-style matrix: TUI+GUI attached, each gets its variant; compose count bounded | S-M (2-3 d) |
| 11d (DONE) | Pixel sidebands: canvas scenes, Tektronix and agents textures as `Surfaces` at the client's cell px; overlay rects for per-cell occlusion; smooth-scroll offsets. Done as capability `gui_pixels` (GUI-surface clients only; one render per distinct client cell px, at most 4) plus `HostMsg::GuiLayer` (overlay rects, scroll phases), and `font_notice` / `HostMsg::FontNotice` for `:font` / `:fontsize` (decision 4). Surface caps on a `gui_pixels` link (`SurfaceLimits::GUI`, both ends): 32 MiB and 4096 px per surface (a full-screen pane on a 4K display at 2x, 3840x2160 backing px, is 31.6 MiB, so typical panes render at the client's own cell px instead of being scaled up), 32 MiB carried per `Surfaces` frame, 64 MiB referenced per placement list, 48 MiB frame cap, 64 MiB/s with a 32 MiB burst; every other client keeps 1 MiB / 2048 px / 2 MiB per frame / 4 MiB frames; the 16-surface count cap is unchanged. Client side: `GuiSurfaces::apply_layer` clips and offsets; the X11 and macOS windows apply `GuiLayer` and `FontNotice` and offer both caps; `tests/thin_gui_x11_e2e.rs` checks a host canvas scene is painted as a surface and a host `:fontsize` reaches the window. | Round trip + caps tests, golden vectors for new types, headless paint tests (extend `gui_paint_tests`) | M-L (5-6 d) |
| 11e (DONE) | Linux/X11 window productionized (from `thin_x11.rs`): event-driven wait on the X connection fd (no 4 ms poll), client-local font zoom, DPI-ready. `--thin-gui` becomes visible, opt-in. Deferred: the host-to-client font notice for `:fontsize` typed at the host (needs a host message; with 11c's attach work), and "surfaces painted" in the e2e (with 11d). | Xvfb e2e: start, type, `kill -9` client, relaunch, same screen (`tests/thin_gui_x11_e2e.rs`); surfaces painted moves to 11d | M (3 d) |
| 11f (DONE, manual QA pending) | macOS CoreText window on the same core (`src/ui/gui_macos/thin_cocoa.rs`, AppKit-free logic in `src/thin/gui/mac_core.rs`): the in-process GUI's CoreText canvas, event-driven (blocks in `nextEventMatchingMask:` until `distantFuture`; a helper thread turns the session's wake pipe into posted application events), client-local zoom `Cmd+=`/`Cmd+-`/`Cmd+0` and `Cmd`/`Ctrl`+wheel, Retina backing scale as DPI (72 x scale), `Cmd+V` pastes the local pasteboard text, `Cmd+Q` or closing the window detaches. Pixel surfaces, overlay clipping, smooth-scroll offsets and the host font notice as in 11d. Deferred: repaint during a live window resize (AppKit's resize loop holds the event loop; the frame catches up when the drag ends), and the `Option` compose policy follows the client's key profile, not the host's. | Manual QA on bigmac (arm64 + Intel), headless paint tests | M (3-4 d) |
| 11g (DONE except the default flip) | Docs, CHANGELOG, config `ui_mode` for GUI, then a later default flip for GUI launches (decision 6). Done: config `gui_ui_mode` (separate from the TUI's `ui_mode`, so a user who pinned the TUI is not moved): `"thin"` opens the thin GUI for a bare GUI launch (`-G`/`--gui` alone or with `-c FILE`, `BILTERM_GUI=1`, a desktop launcher), `"in-process"`/empty/unknown keep the in-process GUI; `--in-process` wins over `--thin-gui` and the config; session and transport flags keep in-process; never on Windows. Rule `thin::choose_gui_with_default`, default `thin::DEFAULT_GUI_UI = InProcess`; a config-selected thin GUI that fails names the `--in-process` fallback. User guide chapter 19 (`docs/user-guide/19-thin-gui.md`), chapter 15, `running.md`, `bilterm.1`, CHANGELOG. Open: the default flip (`DEFAULT_GUI_UI = Thin` on Unix) after the soak, with owner approval; `--in-process` kept two releases after it. | Unit matrix in `thin::tests` (parse, default, bare GUI launch, CLI precedence, config file); `scripts/verify.sh`; e2e matrix at the flip | S (1-2 d) + soak |
| later | Windows: named-pipe transport, then the Win32 window on the same core | | L |

Total for Linux + macOS: about 21-27 engineer-days, close to the plan's 8-12 days for the port
plus the sidebands this spike surfaced. The sidebands (11d) can slip behind 11e/11f if a
cells-only thin GUI is acceptable at first.
