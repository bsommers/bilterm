# Release 3.7.0 readiness plan

Status: PLAN (G6 and G7 done in the release PR; G2-G5 and tagging remain). Date: 2026-12-06. Base: main after wave 1 (QT1, DW1, BW1, TR1, AV0 merged), last tag v3.6.0.
Version choice: 3.7.0 (new user-visible features, no breaking changes; the thin-GUI default flip stays out).

## 1. What ships

Since v3.6.0: chat bridge CB0/CB1 (opt-in `chat-bridge` feature), agent mailbox on by default, pane ids and focus frame,
thin GUI opt-in (`gui_ui_mode`) with live resize, live host upgrade, icon refresh, clipboard reaper, and wave 1:
quick terminal (QT1), drag window to session (DW1), browser window (BW1), minimize tray (TR1), GROUPS window (AV0),
plus the ontology and milestone plans (docs only).

## 2. Gates (all must be green)

| # | Gate | Where | State |
|---|---|---|---|
| G1 | `scripts/verify.sh` on main | Linux host | PASS 268/268 at b13cda1 |
| G2 | `scripts/ci-local.sh` incl. N-1 hand-over (v3.6.0 -> HEAD) | Linux host | to run |
| G3 | macOS build + test of the touched suites (`phase63_window_mode_and_menu`, `group_view_surfaces`, thin GUI tests) | Mac | to run |
| G4 | Mac GUI check (section 3) | Mac, interactive | to do |
| G5 | Windows x64 and ARM64 build + unit tests | Windows VMs | to run |
| G6 | CHANGELOG `[Unreleased]` covers every wave-1 feature, then renamed `[3.7.0]` | repo | DONE (release PR) |
| G7 | Version bump in Cargo.toml, lockfile, flake and man page; user guide sections for QT, TR, BW, GROUPS | repo | DONE (release PR) |
| G8 | Owner decisions in section 5 | owner | DECIDED: 3.7.0, wave 1 on, chat bridge opt-in, thin-GUI flip deferred, Windows unverified |

## 3. Mac GUI check (new)

Why: the TR1 tray and AV0 group-view GUI vector draws are not wired into the renderer yet, and the thin GUI has had no
macOS manual QA. Run on the Mac with a fresh build of main, in `Bilterm.app` and `bilterm --thin-gui`.

Checklist, each item pass/fail with a screenshot in `docs/assets/qa-3.7.0/` (not committed unless wanted):
1. Launch thin GUI, open 3 panes, kill the window, relaunch: same screen (survival).
2. Live resize repaints with no blank flashes.
3. Quick terminal: toggle key, each size preset (full, half V/H, TL/TR/BL/BR, float), cwd selector lists every pane cwd,
   shell lazy start, scope per session vs global.
4. Tray: minimize a window, tray row appears, restore returns it to the same slot, shade and unshade, `:tray` commands.
5. Browser window: `:browser window`, tile/tab/float/pin, PTY-less window survives a session switch.
6. GROUPS window (`G` in Window mode, `:groupview`): tree renders, selection moves, matches `groupview.tree` RPC.
7. Drag a window chip onto a session in the drawer: `[move to <session>]` chip, move completes, quick terminal drag refused with a toast.
8. Window-mode overlay shows rows `W _ + T G` and no key collisions.
9. Font zoom keys, HiDPI scaling, dark and light, menu bar entries.
10. Quit paths: `:quit` detaches, `:quit --end` ends the host.
Failures become issues tagged `release-3.7.0`; renderer gaps (tray, group view GUI draw) are either fixed (QT/TR/AV follow-ups) or
documented as "terminal UI only" in the release notes.

Automation help: `scripts/` gains nothing new; use `mcp__rea__capture_native_ui_scenario` or `screencapture` over SSH for evidence.

## 4. Release steps

1. Close gates G1-G7 on a `release/v3.7.0` branch (PR, owner merges).
2. Tag `v3.7.0` on the merge commit; the `release-binaries` workflow builds macOS and Windows archives
   (`scripts/build-release-mac-win.sh`).
3. Linux archives: `scripts/build-release-assets.sh v3.7.0` on the Linux host, then `--upload` after the workflow finishes
   (both rewrite SHA256SUMS).
4. Smoke each archive on its platform (`bilterm --version`, start, quit).
5. Publish release notes from CHANGELOG; update docs site and package manifests if any.

## 5. Owner decisions

- Version number 3.7.0 vs 3.6.1 (default 3.7.0).
- Ship wave-1 features default-on, or behind config (default: on; the tray and group view are inert until used).
- Chat bridge: stay opt-in and out of release binaries (default: yes).
- Thin GUI default flip stays deferred until the soak (default: yes).
- Windows: ship with the new windows unverified on a real display, or block (default: ship, note in release notes).

## 6. Known gaps to disclose or close

- TR1/AV0 GUI vector layers (tray chip backdrop, per-row rollup bars) are implemented and tested headlessly; they still need a visual check on a Mac and Windows display (item 4).
- CB1 records the bridge source label only for `agent.interrupt`.
- Ontology IRIs are placeholders (`w3id.org/bilterm`), CCO 2.0 equivalents deferred.
- `NodeRef::Pane(session, id)` instead of `pane_key` in AV0; tree mode only.
