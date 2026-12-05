# 04 - Test Strategy

The rebuild must keep ALL existing test coverage: 241 integration test files (2,444 tests) plus 1,158 inline unit tests (about 3,600 total) in 3.5.0, 41 insta snapshots, a 239-stage verify gate. This document (a) states the strategy and rules, (b) maps the original suite by area so every test file has a destination, and (c) defines acceptance tests per feature ID. Sections 5-12 are factual inventory of the original suite produced from the source; treat the appendix list as the porting checklist.

## 1. Principles

1. Coverage is a floor, not a target: for every feature ID in `01` there is at least one named test that fails if the feature is removed (acceptance rule, section 3). The Phase 10 parity audit checks this mechanically.
2. Tests are deterministic: injected clock, seeded RNG (`testkit::Rng`), no wall-clock sleeps (poll with deadline), no network, no real home dir, no process-global env mutation (original used hand-rolled `ENV_LOCK` mutexes; replace with a per-test `TestEnv` that owns a tempdir and passes paths explicitly; where env mutation is unavoidable run that test in its own process via a dedicated integration binary).
3. Short paths: unix socket paths are limited to 103/104 bytes; verify.sh sets a short `TMPDIR` (`/tmp/btv.XXXXXX`). Tests that bind sockets must use `testkit::short_tempdir()`.
4. Hermetic: tests never read the developer's real config/state/runtime dirs. `verify.sh` also isolates `HOME`, `USERPROFILE`, `XDG_*`.
5. Headless first: logic is tested through `Workspace::new_headless(cols, rows)` / `CompositePane::new_headless(id, title, cols, rows)` (names preserved from the original: `WindowManager::new_headless`); PTYs are mock unless the test is explicitly in the `live` tier.
6. Tiers: smoke, unit, integration, system, perf, stress, torture, security (the original `verify.sh --tier`). Every test file declares its tier in a header comment; verify groups (`g:<name>`) are derived from it.
7. Ignored tests need a reason string and appear in `target/verify/skips.txt`; the release gate requires zero unexplained ignores (original had 4: 3 in `echo_latency.rs`, 1 in `perf_render_frame.rs`; these are perf tests that run in the `perf` tier instead of being ignored).
8. Platform gating via `#[cfg]` is allowed only in testkit and for tests of platform seams; skipped tests print `SKIPPED: <reason>` so `skips.txt` captures them.
9. Snapshot (insta) and golden policy: snapshots are reviewed text frames at fixed sizes; changes require a PR note explaining why. `check_classic_goldens.sh` stays as a stage.
10. A flaky test is a P1 bug: no `retry` annotations, no quarantine beyond one PR. See section on flaky catalogue below.

## 2. Test pyramid and layout in the rebuild

| Layer | Where | Count target |
|---|---|---|
| Unit (inline `#[cfg(test)]` or `*_tests.rs`) | each crate `src/` | >= 1,158 (same or higher) |
| Crate integration | `crates/<crate>/tests/` | per crate |
| Workspace integration | `tests/*.rs`, one stage each | >= 236 binaries or merged equivalents with preserved test names |
| Live-driver (real PTY, real daemon) | `tests/live_*.rs` + `testkit::live_driver` | as original (`bilterm_live_driver_suite.rs`, `live_*`, `daemon_*_live`) |
| Compat/differential | `tests/compat_*.rs` + `tests/fixtures/compat/` | new (05 section 11) |
| Arch gates | `tests/arch_*.rs` | R01-R10 |
| Fuzz | `fuzz/` targets, nightly smoke in `--tier torture` | VT scanners, RPC line parser, image headers, session TOML loader |
| Perf | `tests/perf_*.rs`, `echo_latency.rs` | budgets in section 11 below |

Preservation rule: when a test file is merged or renamed, keep each original `#[test]` function name or record `old_name -> new_name` in `docs/rebuild/test-map.tsv`. The count of tests (by name) must be >= the original per area.

## 3. Acceptance tests per feature ID

Each feature ID in `01` gets an acceptance test whose name embeds the ID, for example `fn key_042_ctrl_x_amp_opens_session_find()` or an `insta` snapshot named `win_007_...`. Template by ID prefix:

| Prefix | Acceptance test shape |
|---|---|
| WM-, PANE-, SES-, DRW- | headless workspace: apply Actions, assert model state and a text-frame snapshot at a fixed size (80x24 and 132x43) |
| ACT- | `apply(Origin::Local, action)` succeeds or returns the documented error; plus reachability: at least one declared surface lowers to it |
| KEY-, MOUSE- | feed a `crossterm` event to `decode()`; assert the produced `Action(s)` in each context (global, window mode, drawer, editor, modal) |
| CMD- | parse the colon text (including aliases and error cases) and assert the same Action as the key/RPC route (parity table test) |
| CFG- | default value, validation failure message, `:set`, `config.set` gating, legacy-alias read, `:config save` comment preservation |
| CLI- | `assert_cmd`-style spawn of the binary with temp env: stdout, stderr, exit code |
| UI-, THM-, INSP- | render to text-frame golden; theme palette contrast test (no meaning by colour alone) |
| RPC-, MCP-, HTTP- | transcript test: request line in, response line out, with `api_conformance` style schema check; gating tests per capability (denied by default, allowed with flag); limit tests at boundary +/-1 |
| ATT-, DMN- | live-driver on a temp runtime dir: handshake bytes, version negotiation failure exit 5, kick, restart-live, singleton lock, stale pid |
| CTX-, TMX- | scripted tmux -CC transcript replay; context-bus size cap |
| SEC- | permission bits (0700/0600), symlink refusal, traversal refusal, token redaction, constant-time compare helper used |
| ED-, STUDIO- | editor window headless: keys -> buffer; confinement tests with symlink escape; Studio (if built) loopback only + CSP header |
| BRW-, VID- | synthetic mode (`BILTERM_BROWSER_SYNTHETIC`, `BILTERM_SYNTHETIC_MEDIA`) so no Chrome/ffmpeg needed in the gate; live tests marked platform-gated |
| CLIP-, TTS-, STT- | image budgets and magic-byte caps; TTS golden WAV hash for fixed input; STT with fake provider |
| DOS- | feature `dos` stage: manifest hash verification, fatfs image byte-reproducibility, `fsck.fat`-clean when tool present |
| VT-, PTY- | escape-sequence table tests (`VT conformance` in `01`), fuzz regression corpus, echo-latency and render perf budgets |
| PLAT- | per-OS smoke: `windows-smoke-test.ps1`, install scripts test, macOS short-path test |
| PKG- | starter packs parse and load; examples run under `run <playbook>` |

## 4. Cross-platform test matrix (target)

| Environment | When run | Scope |
|---|---|---|
| Linux x86_64 gnu | every PR (`scripts/verify.sh` full) | everything except `dos` live parts needing QEMU |
| Linux x86_64 with `--features dos` | PRs touching DOS | `dos` stage, fatfs image tests |
| macOS arm64 and Intel (x86_64 via Rosetta) | end of every phase and every PR touching IPC, paths, GUI, PTY | full verify; short TMPDIR socket tests |
| Windows x64 (VM) | end of every phase and PRs touching IPC, paths, PTY, installer | `verify.ps1`, `windows-smoke-test.ps1` (PE arch, CLI, GUI frame render, canvas export, headless playbook, TCP JSON-RPC daemon) |
| Windows ARM64 (Mac-hosted VM) | each release candidate and PRs touching Windows-specific code | same smoke test; known-open: BCryptGenRandom, job objects, PowerShell image path, speech |
| musl static (x86_64, aarch64) | release | build + `--version` + headless smoke |
| BSD | none available; report UNVERIFIED | |
| Hosted GitHub CI | manual `workflow_dispatch` only | optional |

Known original failures to resolve rather than reproduce: 19 `dos::` failures and `session_persists_and_restores_shell_running_commands_and_cwd_per_pane` on Windows (see 02 Q-122..125).

# Part II - Inventory of the original test suite (3.5.0)

## frag-F: Test inventory, harness, gates (snapshot of origin/main, read-only)

Source of truth for every number below: counts taken by `grep -E '^\s*#\[(test|tokio::test)'` over `tests/**/*.rs` and `src/**/*.rs`; line counts via `wc -l`. The numbers in `docs/TEST_COVERAGE.md` ("450+ tests", "120 stages", "<=800 lines") are STALE; use these.

### Totals

| Metric | Value |
|---|---|
| `src/**/*.rs` | 611 files, 182,206 lines (largest: `src/pane/mod.rs` 1196, `src/colon_command/execute_wm.rs` 1124, `src/tmux/mod.rs` 1082, `src/wm/mod.rs` 1072) |
| `tests/**/*.rs` | 241 files, 79,489 lines = 236 top-level integration binaries + 5 support modules (`common/mod.rs` 316, `live_driver_support/mod.rs` 504, `phase51_uniformity_support/mod.rs` 763, `render_fixture/mod.rs` 76, `support/phase60.rs` 148) |
| Integration `#[test]`/`#[tokio::test]` in `tests/` | 2,444 (of which 73 `#[tokio::test]`; only 4 are `#[ignore]`d: 3 in `echo_latency.rs`, 1 in `perf_render_frame.rs`) |
| Inline unit tests in `src/` | 1,158 `#[test]`/`#[tokio::test]` (49 tokio) across 243 files that contain `#[cfg(test)]`; 34 dedicated `*tests*.rs` files (9,430 lines) |
| Grand total | about 3,602 tests (2,444 + 1,158) |
| Insta snapshots | 39 `.snap` in `tests/snapshots/` (11 files use `insta::assert_*`), 2 in `src/dos/launch/snapshots/` |
| Cargo features exercised | default; `dos` (opt-in); `ghostty-vt` (experimental, never in the gate); `gui` |
| Dev-dependencies | `insta 1.42.2`, `tempfile 3.19.1`, `tokio 1.44 (test-util)` only. No proptest/rstest/serial_test: fuzzing is hand-rolled (`common::Rng`), serialisation is hand-rolled `ENV_LOCK` mutexes. |
| Toolchain | `rust-toolchain.toml` channel `1.90`, components rustfmt+clippy |
| Doc-claimed vs real | docs say 120 stages; real full gate = 239 stages (`clippy`, `unit`, `dos`, 236 `t:<file>`) |

#### Inline unit tests per `src/` module (tests count / lines of module)

| module | #tests | lines | feature area |
|---|---|---|---|
| wm | 154 | 38,221 (119 files) | WM, SES, ACT |
| dos | 151 | 10,427 (40 files) | DOS (feature `dos` only, stage `dos`) |
| attach | 130 | 7,029 (35 files) | ATT |
| ui | 118 | 31,759 (80 files) | UI, THM, DRW |
| pane | 97 | 15,901 (41 files) | PANE, CLIP |
| vt | 68 | 8,898 (20 files) | VT |
| (crate root: action, action_tests, command_registry, secure_fs, clipboard, ...) | 58 | 6,286 (15 files) | ACT, CMD, SEC, CLIP |
| daemon | 52 | 5,870 (17 files) | DMN |
| api | 52 | 12,471 (49 files) | RPC, MCP, HTTP |
| input | 46 | 13,233 (52 files) | KEY, MOUSE |
| speech | 43 | 2,728 (15 files) | TTS |
| colon_command | 35 | 9,668 (52 files) | CMD |
| clipboard_image | 26 | 1,174 (4 files) | CLIP |
| traffic | 25 | 2,113 (8 files) | CTX/INSP (traffic monitor) |
| config | 23 | 1,775 (10 files) | CFG |
| editor | 22 | 3,296 (11 files) | ED |
| pty | 21 | 2,539 (12 files) | PTY |
| tmux | 12 | 3,131 (9 files) | TMX |
| cli | 12 | 1,084 (7 files) | CLI |
| remote | 7 | 570 (1 file) | TMX |
| app | 4 | 147 (1 file) | UI/PLAT |
| mcp_console | 2 | 811 (1 file) | MCP |
| swarm | 0 | 1,062 (6 files) | CTX (covered only by tests/phase69*, phase70*, swarm_wiring) |
| stt | 0 | 2,013 (6 files) | STT (covered only by tests/phase58*) |

Largest inline-test files: `src/vt/tests.rs` 29, `src/pane/history_store_tests.rs` 26, `src/api/tests.rs` 21, `src/secure_fs.rs` 20, `src/editor/tests.rs` 20, `src/dos/launch/tests.rs` 18, `src/attach/frame_tests.rs` 17, `src/wm/coordinates_tests.rs` 15.

Coverage floors (`.github/coverage-floor.txt`, percent, a module below its floor FAILs): api 85, cli 94, colon_command 82, config 92, (crate root) 67, daemon 75, input 77, mcp_console 84, pane 81, pty 92, remote 90, stt 70, swarm 92, tmux 92, traffic 91, ui 80, vt 88, wm 84, TOTAL 82. Floor = measured minus 2 points (`COVERAGE_FLOOR_SLACK`), never lowered by hand.

### Test inventory by area

Every one of the 241 files appears exactly once (columns: file name without `tests/` and `.rs`, number of tests in parentheses). Area totals add up to 2,444. Per-file purpose, line count, ignore and cfg gate are in the Appendix at the end.

| area | test files (tests) | #files | #tests | what it proves | maps to |
|---|---|---|---|---|---|
| A01 Test support (non-test modules) | common/mod(0), live_driver_support/mod(0), phase51_uniformity_support/mod(0), render_fixture/mod(0), support/phase60(0) | 5 | 0 | Shared helpers only (0 tests): IsolatedEnv, wait_until, skip, Rng, ShortSocketDir; BiltermLiveDriver; uniformity fixture; render fixture; raw HTTP/WebSocket client. | all |
| A02 VT parser, grid, worker, fuzz | focus_hold_detach_vt_fixes(8), font_scaling_and_dec_line_attrs(3), hardening_canvas_bounds(6), hardening_vt_untrusted_output(14), high_res_pixel_and_ssh_canvas(7), itermcolors_and_paste_fixes(5), tektronix_and_graphical_canvas(5), terminal_torture_and_stress(6), v040_v050_gpu_ghostty_tmux_graphics(3), vt_fuzz_property(8), vt_split_invariance(15), vt_worker_and_snapshot_seam(8), vttest_esctest_fuzz_torture(2) | 13 | 90 | Scanner chunk-invariance, deterministic fuzz, split-byte/parameter-bomb torture, VT worker thread + snapshot seam, untrusted-output memory/time bounds, DEC line attrs, Tektronix/Sixel/Kitty/canvas graphics, layering rule (no vt100_ctt outside src/vt). | VT, DRW, PANE, SEC |
| A03 PTY / process lifecycle | app_loop_wake(3), echo_latency(3), hardening_lifecycle(7), perf_render_frame(1), pty_handover(9), pty_lifecycle(1), pty_writer_thread(7), signalable_pid_invariants(12), vte_f10_quake_hint(3), xterm_modifier_encoding(6) | 10 | 52 | PTY spawn/SIGWINCH dedupe, fd export/adopt, non-blocking writer thread, SignalablePid invariants, panic-guard teardown, event-loop wake/coalescing, latency harnesses (ignored), xterm modifier encoding. | PTY, SEC, KEY, PLAT |
| A04 Pane (CompositePane), prompt, copy/paste, selection | clipboard_command_grammar(3), clipboard_image_paste(8), composite_pane_snapshots(4), copy_off_clears_highlight(3), copy_paste_unicode(11), pane_mail_envelope(5), pane_typography_coverage(21), phase2_prompt_ergonomics(3), phase57_clipboard_paste_and_viewer(4), phase61_window_state_preserved(6), phase62_copy_mode_ergonomics(15), phase62_nested_tui_copy(15), remote_origin_badge(3), render_cache_equivalence(3), render_incremental_wide(1), repaint_surfaces(4), smooth_and_mainframe_page_scrolling(5), status_message_visibility(2), tab_completion_and_streaming(5) | 19 | 121 | Floating prompt over canvas, !ECHO LOCK, completion bar, copy-mode and clipboard grammar/image paste, per-window state preservation, scroll modes, typography, mail envelope, render-cache equivalence, incremental output equals full repaint. | PANE, CLIP, DRW, ACT |
| A05 Window manager, layout, sessions | guard02_pane_transport(6), guard03_focus_isolation(11), layout_profile_coverage(47), layout_profiles_and_autosave(3), panel_dock(2), panel_pin_scale(9), phase3_window_manager(4), phase51_panel_tiling(18), phase53_parity(8), phase53_seam(6), phase53_window_manage(19), phase54_drag_drop_parity(4), phase54_packing_layout(6), phase54_session_map_render(4), phase5_tmux_and_platform(3), phase61_zoom_follows_focus(8), session_end_keeps_app(12), session_find(9), session_keep_empty(12), session_keep_last(7), session_move_saved_target(4), session_order_model(5), session_switch_keeps_panes(12), side_window_focus(16), tab_cycle_focus(9), wm_toggle_key_repeat(3) | 26 | 247 | Splits/z-order/zoom/focus rules, layout profiles+autosave, panel docking/tiling, window move/rename/bulk/undo, treemap session map, session order/keep-last/transfer/switch. | WM, SES |
| A06 Drawer / navigator | drawer_arrow_windows(12), drawer_behaviour_coverage(42), drawer_classic_parity(11), drawer_keyboard_handover(14), drawer_move_actions(5), drawer_stable_session_order(1), navigator_two_line_rows(9), phase50_navigator_drawer(93), phase56_drawer_preview_render(2), phase56_drawer_preview_state(3), phase56_drawer_preview_uniformity(3), phase61_drawer_rows(8), slide_out_drawer_and_telemetry(10) | 13 | 213 | Slide-out drawer docking/visibility, classic goldens, navigator two-line rows, keyboard hand-over, stable session order, move actions, preview (peek). | UI, WM |
| A07 Input: keys, mouse, modals, menus | design_system_coverage(17), input_modal_coverage(34), input_modal_guards_coverage(30), input_modal_wm_coverage(34), input_mouse_wm_coverage(46), input_mouse_wm_coverage_panels(29), linux_fkeys_and_key_routing(9), menubar_mouse_and_leader_m(2), phase46_display_modes(22), phase4_retro_aesthetics(2), phase51_2_command_window(13), phase51_2_fonts_window(14), phase51_2_script_studio(15), phase63_key_profiles(16), phase63_keys_surface_parity(14), phase63_window_mode_and_menu(30), phase71_badge_golden(1), theme_import_coverage(17), tron_lightcycle(9), tron_look(7), voice_and_oia_surface_badge(13) | 21 | 374 | Key tables, leader chords, key profiles/conflicts, modal key handlers, SGR mouse routing, menu bar, display modes, retro/TRON look, design-system tokens, theme import, first-class FONTS/COMMAND/SCRIPT STUDIO windows. | KEY, MOUSE, UI, THM |
| A08 Colon commands, config, CLI | api_config_commands(6), config_commands_edge(17), config_keys_and_cli_args(13), phase19_security_cli(7), phase50_1_parity(7), phase51_api_parity(12), phase51_palette_parity(7), phase51_uniformity(12) | 8 | 81 | Colon grammar and Action lowering, :get/:set/:config, CLI argument errors, palette parity, uniformity matrices. | CMD, CFG, CLI |
| A09 API: JSON-RPC, HTTP, MCP, web | action_reachability(2), agent_guide(12), api_conformance(8), api_error_paths(30), api_http(8), api_mcp_resources(13), api_server_edges(11), malformed_input_robustness(13), mcp_interactive_navigation(2), mcp_list_edge_status(2), phase60_client_isolation_and_static_spa(5), phase60_ws_and_view_model(5), v110_v120_v130_automation_api_mcp_playbooks(4) | 13 | 115 | Same requests through direct dispatch/TCP/HTTP/MCP; auth, limits, origin checks, SSE, WebSocket, error codes, malformed input, MCP console. | RPC, MCP, HTTP, CLI |
| A10 Agents, swarm, find, traffic, context bus, coordinates | agent_echo_lock_parity(7), agent_wait_nonblocking(3), agents_launch_affordances(7), phase50_1_api(12), phase50_1_capture(12), phase50_1_e2e(7), phase50_1_find_input(13), phase50_1_find_ops(17), phase50_1_find_seam(12), phase50_1_find_ui(17), phase50_1_rank(11), phase50_1_redact(4), phase50_1_registry(10), phase50_1_saved(15), phase50_1_surfaces(11), phase50_agent_state(19), phase50_agents_nonmodal(17), phase50_agents_window(70), phase50_gui_render(15), phase50_gui_runtime(7), phase50_traffic(11), phase51_agents_list_cmd(10), phase51_agents_list_core(14), phase51_agents_list_input(16), phase51_agents_list_render(13), phase51_demo_stop(16), phase51_integration(10), phase51_seams(10), phase51_tracer(10), phase52_agent_messaging(17), phase64_layer_dag(7), phase64_traffic_core(8), phase64_traffic_hooks(19), phase64_traffic_surfaces(9), phase64_traffic_window(13), phase66_67_live_agent_control(22), phase68_69_surface_parity(11), phase68_context_bus_and_queue(23), phase69_worktree_swarm_and_dag(19), phase70_agent_swarm_parity(3), phase70_hud_wiring(16), phase70_mission_control_and_replay(46), phase70_swarm_hud(1), phase71_coords_surfaces(4), phase71_hierarchical_coordinates(47), swarm_wiring(2) | 46 | 663 | Agent state/traffic bus, AGENTS list window, find, traffic monitor + byte-boundary audit, context bus, swarm DAG, HUD, hierarchical coordinates. | CTX, TMX, INSP |
| A11 Daemon, attach, session host | attach_a2(3), attach_a7(7), attach_kick(3), daemon_floating_menu(11), daemon_lifecycle_and_pid_fix(7), daemon_ls_lock_record(1), daemon_new(5), daemon_no_pty(5), daemon_resilience_lifecycle(4), daemon_resilience_state(9), daemon_restart_live(3), gui_live_socket(1), live_daemon_detach_attach(3), multi_daemon_cli(2), p4_c1_supervisor(6), p4_c2_limits(5), p4_c4_windows_job(2), phase55_daemon_lifecycle(5), phase55_daemon_lock_and_registry(4), phase55_daemon_parity(2), session_host_p1(4), session_transfer(8) | 22 | 100 | Daemon lifecycle, locks/registry, restart --live, transfer, limits, attach client/kick, session host. | DMN, ATT, PLAT |
| A14 Cross-cutting release/regression/smoke suites | bilterm_live_driver_suite(7), full_suite_battle_and_perf(7), linux_session_regression_and_gui_scaling(6), session_lessons_and_regression_suite(7), smoke_binary_per_os(11), v020_features(1), v030_features(4), v060_v070_v100_release_features(2), v2_phases_30_to_34_integration(3) | 9 | 48 | End-to-end and regression umbrella suites, per-OS binary smoke, architecture backstop (ARCH-R01/R04), perf budget test. | all |
| A12 Remote / tmux / SSH | phase50_1_remote(11), phase51_1_api(12), phase51_1_bridge(19), phase51_1_catalog(9), phase51_1_e2e(5), phase51_1_hold(12), phase51_1_hydrate(18), phase51_1_input(12), phase51_1_io(22), phase51_1_labels(9), phase51_1_link(20), phase51_1_link_seam(17), phase51_1_reconnect(20), phase51_1_ssh_argv(9), phase51_1_tracing(4), phase51_1_transport(20), phase51_1_uniformity(6), ssh_tmux_tdd_regression(7), tmux_link_live(1), tmux_link_transcripts(12) | 20 | 245 | Persistent SSH+tmux link brain, bridge, pumps, transcripts. | TMX |
| A13 Editor, browser, video, STT, TTS, DOS | browser_canvas_tui_and_url_edit(8), browser_cdp_live(1), browser_gui_surface(2), browser_pane_close_isolation(3), dos_surface_parity(2), editor_api_confinement(6), editor_artifact_hardening(13), editor_menu(7), editor_surface_parity(11), phase58_stt_module_and_providers(11), phase58_stt_wm_and_surface_parity(5), phase59_browser_canvas(4), phase59_video_canvas(4), record_confinement(4), speech_surface(6), video_canvas_tui_and_ffmpeg(8) | 16 | 95 | Built-in editor surfaces/hardening, Chrome CDP canvas, video canvas, STT providers, speech, DOS verbs. | ED, BRW, VID, STT, TTS, DOS |

#### Reverse index: feature prefix to primary tests

| prefix | primary tests (integration binaries, plus inline modules) |
|---|---|
| WM | phase3_window_manager, guard02/guard03, side_window_focus, tab_cycle_focus, phase61_zoom_follows_focus, panel_*, phase51_panel_tiling, layout_profile*; `src/wm/**` inline |
| PANE | composite_pane_snapshots, phase2_prompt_ergonomics, tab_completion_and_streaming, phase61_window_state_preserved, pane_*; `src/pane/**` |
| DRW | render_cache_equivalence, render_incremental_wide, perf_render_frame, hardening_canvas_bounds, tektronix_*, high_res_*; `src/ui/canvas_cache.rs` |
| ACT | action_reachability, phase51_uniformity, phase*_parity; `src/action_tests.rs`, `src/command_registry.rs` |
| SES | session_*, phase53_*, drawer_move_actions, session_find, session_transfer |
| KEY | phase63_*, linux_fkeys_and_key_routing, xterm_modifier_encoding, wm_toggle_key_repeat, input_modal_*; `src/input/**` |
| MOUSE | input_mouse_wm_coverage(+_panels), menubar_mouse_and_leader_m, guard03_focus_isolation |
| CMD | clipboard_command_grammar, phase53_seam, phase51_agents_list_cmd, config_commands_edge; `src/colon_command/**` |
| CFG | api_config_commands, config_commands_edge, config_keys_and_cli_args; `src/config/**` |
| CLI | smoke_binary_per_os, phase19_security_cli, config_keys_and_cli_args, multi_daemon_cli; `src/cli/**` |
| UI / THM | design_system_coverage, theme_import_coverage, phase46_display_modes, phase4_retro_aesthetics, tron_*, phase71_badge_golden, snapshots; `src/ui/**` |
| INSP | phase50_*, phase64_traffic_* (traffic monitor), v030 inspector test |
| RPC / MCP / HTTP | api_conformance, api_error_paths, api_http, api_mcp_resources, api_server_edges, mcp_*, phase60_*, malformed_input_robustness, v110_*; `src/api/**` |
| ATT | attach_a2, attach_a7, attach_kick, live_daemon_detach_attach; `src/attach/**`; `scripts/attach_smoke.py` |
| DMN | daemon_*, phase55_*, p4_c*, multi_daemon_cli, session_host_p1, signalable_pid_invariants; `src/daemon/**` |
| CTX | phase68_*, phase69_*, phase70_*, phase71_*, swarm_wiring, agent_* |
| TMX | phase51_1_*, tmux_link_*, ssh_tmux_tdd_regression, phase50_1_remote, phase5_tmux_and_platform; `src/tmux/**` |
| SEC | phase19_security_cli, hardening_*, editor_api_confinement, record_confinement, phase55_daemon_lock_and_registry, phase64_layer_dag; `src/secure_fs.rs` |
| ED | editor_*; `src/editor/**` |
| STUDIO | phase51_2_script_studio, bilterm_live_driver_suite (batch playbooks) |
| BRW / VID | browser_*, phase59_browser_canvas, phase59_video_canvas, video_canvas_tui_and_ffmpeg |
| CLIP | phase57_*, clipboard_*, copy_*, phase62_*; `src/clipboard_image/**` |
| TTS / STT | speech_surface, voice_and_oia_surface_badge; phase58_stt_*; `src/speech/**` |
| DOS | dos_surface_parity (feature `dos`), `src/dos/**` inline (stage `dos`) |
| VT / PTY | vt_*, vttest_*, pty_*, hardening_vt_*, app_loop_wake, echo_latency |
| PLAT | smoke_binary_per_os, p4_c4_windows_job, windows-smoke-test.ps1, verify.ps1 |
| PKG | `scripts/tests/install_prebuilt_test.sh`, `scripts/tests/release_dos_names_test.sh` (not in verify.sh) |

### Headless harness

Constructors (all in `src`):
- `WindowManager::new_headless(rows: u16, cols: u16)` (`src/wm/mod.rs:660`). NOTE argument order is rows, cols (CLAUDE.md says cols, rows). It builds `CompositePane::new_headless(1, rows, cols)` then `from_initial_pane(pane, true)`; no OS process, no PTY. `WindowManager::spawn_default` is the live counterpart.
- `CompositePane::new_headless(id, rows, cols)` (`src/pane/mod.rs:241`): canvas rows = rows-1 (min 1), cols min 1, scrollback 2000 lines, `session=None`, `HistoryStore::new_headless(id)` (history never touches disk). Default badges minimal (`show_version_badge=false`, scroll badge not explicit) so insta snapshots stay stable; live panes enable them.
- `AutomationControlPlane::new_headless(rows, cols)` (`src/api/rpc.rs:417`): the RPC dispatcher around a headless WM (`dispatch_method`, `handle_jsonrpc_line`).
- Others: `QuickTerminal::new_headless`, `HistoryStore::new_headless`.
- Transport fakes: `TmuxControlSubprocess::from_channels(...)` / `from_channels_budgeted` (`src/tmux/mod.rs:853/868`) feed recorded or synthetic `tmux -CC` lines through channels, no ssh/tmux ever started (used by 15 test files: phase50_1_remote, phase51_1_bridge/api/link/tracing/labels/io/link_seam/e2e/uniformity, phase64_traffic_hooks, ssh_tmux_tdd_regression, vt_worker_and_snapshot_seam, tmux_link_transcripts, phase50_1_e2e). Fake clock: reconnect brain takes `now_ms`, nothing sleeps. Mocked clipboard image source (`clipboard_image_paste`). Fake QMP server on loopback in `src/dos/backend/textbuf_tests.rs`. `Metered` stream wrappers and loopback sockets for traffic hooks.
- Rendering without a terminal: `ratatui::backend::TestBackend` / `Buffer` (`render_wm_text` helpers), GUI path through `GuiWorkspaceRenderer` + `GuiFrameSurface` (`quads`, glyph list), rasterised RGBA/PPM.

`tests/common/mod.rs` (included by 29 files via `mod common;`):
- `skip(reason)`: writes `SKIPPED <thread-name>: <reason>` straight to the stderr handle (bypasses libtest capture); `verify.sh` greps these into `target/verify/skips.txt`. Compile-time-known skips use `#[cfg_attr(cond, ignore = "reason")]`.
- `wait_until(timeout, cond) -> bool`: polls every 10 ms; `PROCESS_DEADLINE` = 30 s.
- `shell_command(script)`: `/bin/sh -c` on Unix, `%COMSPEC% /C` on Windows; `echo_script`, `has_program`, `free_loopback_port`.
- `Rng` (SplitMix64 seeded xorshift64*): `new(seed)`, `next_u64`, `below`, `byte`, `chance(one_in)`, `pick`, `bytes`: identical streams on every OS.
- `IsolatedEnv`: `tempfile` dir under a SHORT root (`/tmp/btXXXXXX` on Unix) with `home config state data runtime appdata/{roaming,local} tmp` (0700); `apply(cmd)` sets HOME USERPROFILE APPDATA LOCALAPPDATA XDG_{CONFIG,STATE,DATA,RUNTIME}_HOME BILTERM_RUNTIME_DIR TMPDIR TEMP TMP, sets `BILTERM_RELAUNCHED=1` (never pop a terminal window), and removes BILTERM_SOCKET, BILTERM_INSTANCE_PID, BILTERM_WORKSPACE_ID, BILTERM_PANE_ID, BILTERM_TOKEN_FILE, BILTERM_GUI, BILTERM_TERMINAL, TERMINAL, TMUX. `bilterm(args)` builds `CARGO_BIN_EXE_bilterm` with stdin null; `run()` enforces `run_with_deadline` (kills and fails after 30 s, drains stdout/stderr on threads); `token_file()` writes a 0600 bearer file.
- `KillOnDrop(Child)`, `run_with_deadline`, `stdout_of`, `stderr_of`.
- `ShortSocketDir` (unix): `/tmp/bt-<pid>-<n>` private dir via `secure_fs::create_private_dir_all`; `sock(name)` and `assert_sock_path_fits` enforce `SUN_PATH_MAX = 103` bytes (macOS `sun_path` is 104). `short_root()` / `short_tempdir()`.

`tests/live_driver_support/mod.rs` + `tests/bilterm_live_driver_suite.rs` (7 tests): `BiltermLiveDriver` has four modes. (1) `new_tui(cols, rows)`: takes the process-wide `HERMETIC_ENV_LOCK` mutex (poison-tolerant), makes a `tempfile::tempdir` with home/config/state/data/sessions/snapshots (0700), `set_var`s HOME USERPROFILE APPDATA LOCALAPPDATA XDG_* BILTERM_SESSION_DIR, builds `WindowManager::new_headless(rows-1, cols)` with `config.session_dir` pinned; helpers `press_key`, `type_text`, `clear_and_type`, `click`, `right_click`, `drag`, `run_colon`, `render_buffer`, `screen_text`, `assert_screen_contains`, `sync_layout`. (2) GUI: `render_gui_surface`, `rasterize_rgba`, `run_platform_gui_dump` (`bilterm --gui-dump`; Linux wraps in `xvfb-run -a` if present, macOS/Windows run directly). (3) Subprocess: `spawn_mcp_stdio()` returning `McpLiveClient {send_raw_line, request, call_tool}`, `run_cli`, `drive_rpc_in_memory` (collects `rpc_events`). (4) Batch: `load_bt_script`, `step_bt_script`, `run_bt_script`, `run_playbook_toml -> PlaybookReport`.

Other harness conventions:
- 26 test files each define their own `static ENV_LOCK: Mutex<()>` and `sandbox()` that `set_var`s XDG_*/HOME to a tempdir (174 `set_var` call sites). Process-global env is the isolation mechanism inside a test binary; each `tests/*.rs` is its own process, so locks never cross files.
- 12 files spawn the real binary (`CARGO_BIN_EXE_bilterm`); 23 files spawn real PTYs or `/bin/sh`.
- Time: 60 `std::thread::sleep` calls in 36 files remain; the rule (TEST_COVERAGE 8.4) is deadlines via `wait_until`, not sleeps.
- Layout: `#[path = "support/phase60.rs"] mod support;` (raw HTTP + RFC 6455 masked-frame client) in phase60_* and phase64_traffic_hooks.
- `scripts/verify.sh` exports a private env for every stage (see below) so the developer's real state is unreachable even for tests that forget isolation.

### verify.sh gate

File: `scripts/verify.sh` (529 lines, bash 3.2 compatible: no `mapfile`). `set -uo pipefail`, `cd` to repo root, `OUT=target/verify`.

Environment it sets for every stage: `CARGO_BUILD_JOBS` = `nproc` | `sysctl -n hw.ncpu` | `$NUMBER_OF_PROCESSORS` | 4. `VERIFY_STATE=$(mktemp -d /tmp/btv.XXXXXX)` (falls back to `$TMPDIR` if /tmp unwritable), removed by `trap ... EXIT`. Exports `XDG_STATE_HOME=$VS/state`, `XDG_CONFIG_HOME=$VS/config`, `XDG_DATA_HOME=$VS/data`, `HOME=USERPROFILE=$VS/home`, `APPDATA=$VS/appdata/roaming`, `LOCALAPPDATA=$VS/appdata/local`, `TMPDIR=$VS/t`, `XDG_RUNTIME_DIR=$VS/r` (chmod 700). `CARGO_HOME`/`RUSTUP_HOME` pinned to the real ones first. On MINGW/MSYS/CYGWIN `SHELL` is unset (a real Windows launch has none; product falls back to COMSPEC). Short `/tmp` root is deliberate (macOS `sun_path` 104 bytes, ssh ControlPath).

Stage names, in default (`full`) order, from `all_stages()`:
1. `clippy` -> `cargo clippy -q --all-targets -- -D warnings`
2. `unit` -> `cargo test -q --lib --bins --no-fail-fast[ -- <pat>]`
3. `dos` -> `cargo clippy -q --features dos --lib --bins -- -D warnings && cargo test -q --features dos --lib dos:: --no-fail-fast`
4. one `t:<name>` per `tests/*.rs` in glob (alphabetical) order -> `cargo test -q --test <name> --no-fail-fast[ -- <pat>]` (236 stages)
Plus on request: `fmt` -> `cargo fmt --check` (opt-in only, legacy drift), and security stages `semgrep|cargo-audit|cargo-deny` -> `bash scripts/sec-tool.sh <tool>`.
Stage count full = 239. Default `--quick` = `clippy unit`.

Flags: `--quick`; `--failed` (re-run stages marked FAIL in summary.tsv; prints `PASS nothing-failed` when none); `--integration` (every `t:*`, no clippy/unit); `--shard K/N` (validated `^[1-9][0-9]*/[1-9][0-9]*$`, K<=N; keeps clippy/unit and every N-th `t:*` round-robin starting at K, awk `i++ % n == k-1`); `--tier smoke|unit|integration|system|perf|stress|torture|security`; `--only a b ...` (stage names or `g:<group>`); `--match <pat>` (appended after `--` to cargo test stages); `--coverage` (after stages, `cargo llvm-cov --summary-only > target/verify/coverage.txt`); `--xvfb` (wrap each stage in `xvfb-run -a bash -c` on Linux when present); `--fmt`; `--list`; `--groups`; `--status`. Unknown option prints usage, exit 2. Missing args exit 2. Unknown stage exit 2.

Tiers: smoke = `unit`; unit = `clippy unit`; integration = 24 named binaries (composite_pane_snapshots, phase2_prompt_ergonomics, phase3_window_manager, phase4_retro_aesthetics, phase5_tmux_and_platform, slide_out_drawer_and_telemetry, itermcolors_and_paste_fixes, theme_import_coverage, drawer_classic_parity, drawer_behaviour_coverage, panel_dock, panel_pin_scale, phase51_panel_tiling, phase53_window_manage, layout_profile_coverage, layout_profiles_and_autosave, pane_typography_coverage, design_system_coverage, linux_session_regression_and_gui_scaling, high_res_pixel_and_ssh_canvas, font_scaling_and_dec_line_attrs, tektronix_and_graphical_canvas, v040_v050_gpu_ghostty_tmux_graphics, copy_paste_unicode); system = 14 (phase50_1_e2e, phase51_1_e2e, phase51_integration, v110_v120_v130_automation_api_mcp_playbooks, mcp_interactive_navigation, mcp_list_edge_status, api_conformance, api_error_paths, api_http, api_mcp_resources, api_server_edges, phase50_agents_window, live_daemon_detach_attach, bilterm_live_driver_suite); perf = full_suite_battle_and_perf, phase64_traffic_core; stress = torture = terminal_torture_and_stress, vttest_esctest_fuzz_torture; security = phase19_security_cli, security_hardening_audit (file does not exist, silently skipped by the `-f` guard), then `semgrep cargo-audit cargo-deny`. Tier members are filtered by `[ -f tests/<x>.rs ]`.

Groups (`--groups`): g:lint (clippy unit dos); g:ui; g:vt; g:wm; g:api; g:security (phase19_security_cli semgrep cargo-audit cargo-deny); g:perf (full_suite_battle_and_perf terminal_torture_and_stress); g:find (14 phase50_1_* binaries; listed by `--groups` but accepted by `--only`).

Execution model: if >=4 stages are selected, ONE pre-build `cargo test -q --no-run` with `--lib --bins` for `unit` and `--test <n>` for each `t:` stage (log `target/verify/prebuild.log`, failures ignored: the owning stage reports). Then stages run SERIALLY in a loop: `bash -c "<cmd>" >$d/log 2>&1` (or via xvfb-run); `d=target/verify/<stage with ':' replaced by '_'>` (so `t:foo` -> `t_foo/`), deleted and recreated per run.

Output contract (the one rule an agent needs): stdout is exactly ONE line:
- `PASS <passed>/<total> <secs>s`
- `FAIL <k>/<total>: <space-separated failing stages> -> target/verify/<stage>/fail.txt`
- `NORUN` for `--status` with no summary; `PASS nothing-failed`; `no stages selected (try --list)` exit 2.
Exit code 0 all pass, 1 any fail, 2 usage. Files under `target/verify/`: `STATUS` (PASS|FAIL), `summary.tsv` (`stage<TAB>PASS|FAIL<TAB>secs`; partial runs merge by replacing only the stages they ran; a full unsharded run rewrites it, sorted `-u -k1,1`), `report.md` (summary table + failure details), `junit.xml` (`<testsuites name="bilterm-verify">`, one `<testcase classname="verify">` per stage, `<failure>` CDATA with fail.txt), `coverage.txt`, `skips.txt`, and per stage `<stage>/status`, `<stage>/log`, `<stage>/fail.txt` (only on FAIL).
`fail.txt` construction: awk over the log keeps each `panicked at` line plus the next 4 non-empty lines (dropping `note: run with`), and lines matching `^(error|warning)(\[|:)`, `^---- `, `^test .* FAILED`, `^failures:`, indented identifier lines, `^Diff in`, `^ *--> `; falls back to `tail -n 20`; then `cut -c1-600 | awk '!seen[$0]++' | head -60`. (Docs say <=40 lines; real cap is 60.)
`skips.txt`: for each `t_*`, `unit`, `semgrep`, `cargo-audit`, `cargo-deny` log: `IGNORED<TAB><stage><TAB><n> test(s) marked #[ignore] ...` (summed from `test result:` lines) and every `SKIPPED ...` line prefixed by the stage name.

`scripts/verify.ps1` (53 lines): finds Git for Windows `bash.exe` (prefers `<git>/bin`, `<git>/usr/bin`, then Program Files/LocalAppData Git, then PATH bash excluding `\Windows\System32\` WSL launcher), prints `FAIL bash not found...` exit 2 if absent; `--coverage` as first arg delegates to `scripts/coverage.sh`; otherwise `bash scripts/verify.sh @args`. No separate logic.

`scripts/ci-local.sh` (merge gate, host platform only): private `XDG_RUNTIME_DIR=$(mktemp -d /tmp/btrt.XXXX)`; stages in order `build` (`cargo build --locked`), `verify` (`scripts/verify.sh` or `--quick`), `goldens` (`scripts/check_classic_goldens.sh`), `deny` (`cargo deny check`; FAIL if cargo-deny missing), optional `coverage` (`--coverage` -> `scripts/coverage.sh`). One line per stage `name PASS|FAIL secs last-log-line`, final `CI-LOCAL PASS` or `CI-LOCAL FAIL: <stages> -> target/ci-local/<stage>.log`; exit 0/1/2.

`scripts/coverage.sh`: `cargo llvm-cov`, modes full | `--quick` (unit only, skips floor) | `--report` | `--gaps [N=25]` | `--update-floor`. Result tree `target/coverage/{STATUS,modules.tsv,summary.md,gaps.txt,lcov.info,html/,run.log}`; per-module table keyed by first dir under `src/` (root files -> `(crate root)`); floor file `.github/coverage-floor.txt` (`module<TAB>min_percent`); one line `PASS coverage N%` / `FAIL coverage N%: <module> X%<floor%`; exit 0/1/2.

`scripts/check_classic_goldens.sh`: requires >=11 files `tests/snapshots/drawer_classic_parity__*.snap`; each must have exactly ONE commit in `git log` (immutable goldens); `git status --porcelain tests/snapshots/` must be empty; no `*.snap.new`; prints `GOLDENS OK <n>` (currently 11) or `GOLDENS FAIL: <reason>`.

`scripts/sec-tool.sh semgrep|cargo-audit|cargo-deny`: missing tool or unreachable advisory DB (regex `failed to fetch|couldn.t fetch|could not resolve|network|timed out|Connection refused|failed to open advisory|unable to (connect|resolve)`) prints `SKIPPED <stage>: <reason>` and exits 0; real findings exit 1. `cargo audit --db $CARGO_HOME/advisory-db`.
`scripts/semgrep-gate.py`: runs `.semgrep/bilterm.yml` over `src` and `tests`; compares per `(rule, file)` count against `.semgrep/baseline.tsv` (`rule<TAB>file<TAB>count`, 34 lines); fails only on increases; `--update-baseline` rewrites. Rules: `bilterm-unsafe-without-safety-comment` (WARNING, src+tests), `bilterm-temp-path-outside-secure-fs` (WARNING; `std::env::temp_dir()`, `env::temp_dir()`, literal `"/tmp..."` in src, excluding `src/secure_fs.rs`, `*tests.rs`, `*_tests.rs`), `bilterm-html-interpolates-secret` (ERROR; format!/write! HTML with identifier token/secret/api_key). This is the ONLY automated check of the "secure_fs everywhere" convention.

Doc-coverage gates (manual, NOT wired into verify.sh or ci-local.sh): `check_phase50_doc_coverage.sh` (base commit `0915792`; every `:agents`/`:drawer` completion verb from `src/pane/completion.rs` must appear as `:<cmd> <verb>` in `docs/user-guide/11-navigator-sidebar-and-agent-traffic.md`; index must link it; prints `DOCS OK 57+`), `check_phase50_1_doc_coverage.sh` (`:find`/`:finder` verbs + gap list G1..G10 whole-token), `check_phase51_1_doc_coverage.sh` (SSH+tmux link verbs, chords, states, API methods; `PHASE51_1_DOCS_PART=1` for partial), `check_phase64_doc_coverage.sh` (every `:traffic` verb, `traffic.snapshot|history|window|reset|config`, `bilterm_traffic`, `:netmon`, `Ctrl+Alt+T`, `Ctrl+X $` in `docs/user-guide/13-traffic-monitor.md`). Each prints `DOCS OK <n>` or `DOCS FAIL: <reason>`.

Other scripts: `scripts/attach_smoke.py` (Unix only, not in verify.sh: real PTY client `bilterm attach` against `--headless --host-ptys --attach`; checks socket exists and mode 0600-class, rw client sees output, `Ctrl-] d` detaches exit 0, `--ro` input not applied, host kill yields non-zero client exit; prints `PASS/FAIL <what>`); `scripts/windows-smoke-test.ps1 -Archive <zip> [-ExpectArch aarch64|x86_64]` (installs via `install.ps1` under Windows PowerShell 5.1; checks: PE machine type, `--version`, `--help`, `ls`, `--gui-dump` PPM, `plot -o PNG`, headless playbook starter pack 03, headless daemon + `ctl workspace.status` over TCP 127.0.0.1:7370 with bearer token; exit code = number of failed checks); `scripts/worktree.sh new|relocate-target|where` (worktree root: `$BILTERM_WORKTREE_ROOT` > `git config bilterm.worktreeRoot` > parent of main checkout; target root: `$BILTERM_TARGET_ROOT` > `bilterm.targetRoot`; names `[A-Za-z0-9._-]+` not starting with `.`; creates dirs 0700; symlinks `target/`); `scripts/ci_report.sh` (turns the last verify run into CI log groups + job summary, always exit 0); `scripts/tests/install_prebuilt_test.sh` (fake release over localhost python http.server, fake cargo that fails if invoked) and `scripts/tests/release_dos_names_test.sh` (name/alias/feature composition for `--dos`, via `scripts/lib/release-dos.sh`); `build-*.sh`, `install.*`, `setup.*`, `dos-spike-install.sh`, `gen-screenshots.sh` are packaging, not tests.

CI workflows: `.github/workflows/ci.yml` is `workflow_dispatch` only (hosted CI deliberately off; merge gate is local). Jobs: `plan` (matrix JSON), `quick` (per cell: `cargo build --locked`, `verify.sh --only clippy`, `--only unit`, `--only t:smoke_binary_per_os`, `ci_report.sh`), `integration` (`verify.sh --integration --shard K/3`, K in 1..3, per cell), `coverage` (linux-x86_64: `cargo-llvm-cov 0.9.1` pinned, `scripts/coverage.sh`, uploads lcov/html artifact 14 days), `deny` (`cargo-deny-action`). Six cells: linux-x86_64 (`ubuntu-latest`), linux-arm64 (`ubuntu-24.04-arm`), macos-arm64 (`macos-latest`), macos-x86_64 (`macos-15-intel`), windows-x86_64 (`windows-latest`), windows-arm64 (`windows-11-arm`). Windows cells `experimental: true`: build + clippy are hard gates, unit/smoke/integration are `continue-on-error` (open item WIN-TESTS). Branch-protection check names to preserve: `clippy + quick verify (ubuntu-latest)`, `clippy + quick verify (macos-latest)`, `cargo-deny`. `release-binaries.yml` is manual (`tag` input), builds macOS + native MSVC Windows archives via `scripts/build-release-mac-win.sh "$TAG" --upload`. Env `CARGO_INCREMENTAL=0`, `CARGO_PROFILE_DEV_DEBUG=0`.

### Cross-platform matrix

Gating in `tests/`:
- 27 files carry `#![cfg(unix)]` (whole binary compiles to nothing on Windows): action_reachability, agent_echo_lock_parity, app_loop_wake, attach_a2, attach_a7, attach_kick, browser_cdp_live, browser_pane_close_isolation, daemon_lifecycle_and_pid_fix, daemon_no_pty, daemon_resilience_lifecycle, daemon_restart_live, echo_latency, editor_artifact_hardening, editor_menu, editor_surface_parity, gui_live_socket, multi_daemon_cli, pane_mail_envelope, phase66_67_live_agent_control, phase68_69_surface_parity, pty_handover, pty_writer_thread, remote_origin_badge, session_host_p1, session_transfer, tmux_link_live (27 files; p4_c2_limits has an inner `#[cfg(unix)]` item only). `live_daemon_detach_attach` and `signalable_pid_invariants` use `cfg_attr(not(unix), allow(unused_imports))` (compile everywhere, unix bodies).
- Windows only: `tests/p4_c4_windows_job.rs` (`#![cfg(windows)]`, 2 tests: Job Object memory limit stops a hog; guard kills process tree on drop).
- Feature gated: `tests/dos_surface_parity.rs` (`#![cfg(feature = "dos")]`, 2 tests): compiled to 0 tests in the default build and NOT run by the `dos` stage (that runs `--lib dos::` only).
- Linux only (`#[cfg(target_os = "linux")]`): 7 tests in phase64_traffic_hooks, 3 in session_find (OS-attribute `/proc` lookup), 2 in p4_c2_limits (systemd user scope; watchdog test runs on Linux and macOS).
- `#[cfg_attr(windows, ignore = "drives a POSIX /bin/sh child; the Windows PTY path is covered by tests/smoke_binary_per_os.rs")]`: composite_pane_snapshots:89, smooth_and_mainframe_page_scrolling:325, phase58_stt_module_and_providers:263, vt_worker_and_snapshot_seam:308, pty_lifecycle:7, video_canvas_tui_and_ffmpeg:41 and :53.
- `#[cfg_attr(not(target_os = "linux"), ignore = "product gap: pid_is_zombie is Linux-only (/proc)...")]`: daemon_resilience_lifecycle:70. `#[cfg_attr(not(unix), ignore = "non-TTY interactive launch is only characterised on Unix so far")]`: smoke_binary_per_os:165.
- Opt-in by env var (return early, so they pass when not enabled): `BILTERM_TMUX_LIVE=1` (tmux_link_live, also needs a `tmux` binary), `BILTERM_BROWSER_CDP=1` (browser_cdp_live, browser_pane_close_isolation; needs real Chrome). `BILTERM_PERF_ITERS` (default 200) for perf_render_frame.
- `#[ignore]` tests (4 in `tests/`, 7 in `src/`): tests/echo_latency.rs (3, "wall-clock measurement"), tests/perf_render_frame.rs (1, "measurement harness; run explicitly with --ignored --nocapture"), `src/vt/garble_tests.rs:46` (KNOWN FAILING: engine ignores VS16 width, ratatui says 2), `src/clipboard_image/source.rs:375` (needs `BILTERM_EXPECT_CLIPBOARD_IMAGE=1`), `src/dos/backend/qemu.rs:604`, `src/dos/backend/textbuf_tests.rs:295`, `src/dos/launch/tests.rs:398` (needs `qemu-system-i386` with curses), `src/dos/image/tests_e2e.rs:274` (boots real QEMU; `BILTERM_DOS_SMOKE=1`, `BILTERM_DOS_SMOKE_DIR`).
- Real-binary smoke per OS: `smoke_binary_per_os` (11 tests): `--version/-V/-v` prints `bilterm <BILTERM_VERSION>`, `--help` lists entry points, generator switches (completions/man), `ls` in a fresh profile touches no real state, CLI subcommand mistakes exit 2 with usage, `cli`/`ctl` fail fast with no instance, missing token file / playbook reported, unknown switch without a TTY exits (no hang), scripted MCP stdio session, scripted RPC session against a headless daemon on loopback TCP, PTY child output reaches the screen (uses `common::skip` if the OS refuses a PTY). This is the only test that must pass on Windows PTY (ConPTY).
- Platform-specific mechanisms under test: macOS `Option` dead keys and held-Ctrl leader (session_lessons lesson 1), macOS memory watchdog (p4_c2), Windows Job Objects (p4_c4), ConPTY, `sun_path` 104 limit (ShortSocketDir), macOS ptmx contention (do not spawn 50+ login shells).
- OS parity of the gate: Linux/macOS run `scripts/verify.sh`; Windows runs `pwsh scripts/verify.ps1` (Git Bash) or `bash scripts/verify.sh`; `--xvfb` only matters on Linux. Cross-checking other targets from Linux: `cargo clippy -q --all-targets --target <t>` for aarch64-unknown-linux-gnu, x86_64/aarch64-apple-darwin, x86_64/aarch64-pc-windows-msvc (compile+lint only).
- Manual hosts: macOS and Windows (x64, ARM64) are exercised via a Mac build host over SSH and a Windows VM (`scripts/build-windows-vm.sh`, `scripts/windows-smoke-test.ps1`), not by the local gate.

### Flaky-test catalogue

Evidence from git history (`git log --grep=flak`), test comments and `docs/LESSONS_LEARNED*.md`. Pattern: each fix removed a shared-global or timing dependency instead of adding retries.

| id | symptom / cause | fix pattern | where |
|---|---|---|---|
| FL-01 | `spawned_child_pty_receives_bilterm_env` raced `client_socket_resolution_order`: `LiveRpc::start` sets the process-global live socket env; failed ~1 in 5 under load (f23a1d3) | serialise tests that touch the same process global with one `Mutex` | tests/phase66_67_live_agent_control.rs |
| FL-02 | `list_active_ignores_dead_lock_and_stale_socket` vs `stop_daemon_falls_back_to_registry_and_kills_live_pid`: a child forked (spawning `sleep`) while a test held a listener inherits the fd until exec, so a "stale" socket accepts a connect and a pid-0 entry appears; measured 9/80 failures before, 0/150 after (63c6b47) | shared lock serialising spawn-vs-listener tests; print result on failure; unit test tolerates inherited listener fd (bb78cee) | tests/daemon_lifecycle_and_pid_fix.rs, src/daemon |
| FL-03 | drawer hover test read the developer's saved sessions; DOS poller test timing (36766c0, PR 193) | hermetic fixture (pin `session_dir` to tempdir); deterministic wait for a frame instead of sleep; harden poller | src/input/drawer_hover_tests.rs, src/dos/backend/textbuf_tests.rs |
| FL-04 | tests read real XDG state / saved sessions (34ae639; P2 "Test Hermeticity") | `verify.sh` exports private HOME/XDG_*/APPDATA/LOCALAPPDATA/TMPDIR/XDG_RUNTIME_DIR; tests use `IsolatedEnv` or `ENV_LOCK`+`sandbox()` | scripts/verify.sh, tests/common |
| FL-05 | keep-last expectation and `app_loop_wake` ended app nondeterministically after default `session_on_empty=keep-last` (8cbdeb0) | tests pass an explicit End/`:quit!` and set the mode explicitly | tests/app_loop_wake.rs, session_keep_*.rs |
| FL-06 | `app_loop_wake`: asserting `pty_wakes > draws` failed on loaded CI (618 draws vs 450 wakes) | assert only the monotone bound `draws <= elapsed/FRAME_FLOOR + 1` ("slowness can only reduce draws, so cannot flake") and `worst input turns <= 2` | tests/app_loop_wake.rs |
| FL-07 | subprocess tests hung when the child inherited pipes / stdin | always `.stdin(Stdio::null())` plus `run_with_deadline` (kill after 30 s) | LESSONS_LEARNED s8, tests/common |
| FL-08 | 50+ parallel login-shell spawns made `~/.zshrc` slow and contended on `/dev/ptmx` (macOS) | prefer `new_headless`; live PTYs use `/bin/sh -c` with explicit 5 s poll deadlines | LESSONS_LEARNED s8 |
| FL-09 | Unix socket paths exceed `sun_path` (104) on macOS because `$TMPDIR` is ~50 bytes (#190, 30fb2d9, 8e6b31e) | `ShortSocketDir` / `short_tempdir` under `/tmp/bt...`; assert path length up front; verify.sh uses `/tmp/btv.XXXXXX` | tests/common |
| FL-10 | `ENOENT` race: `remove_file` then `create` of shared runtime files | write sibling `.tmp-<pid>-<seq>` 0600 then atomic rename (`secure_fs`) | src/secure_fs.rs |
| FL-11 | unlinking live sockets on `PermissionDenied` | only `ConnectionRefused`/`NotFound` means stale | src/daemon |
| FL-12 | new default OIA badges churned 13 insta snapshots | headless panes default to minimal badges (`show_version_badge=false`); live panes enable them | `CompositePane::new_headless` |
| FL-13 | wall-clock latency/perf tests unreliable in debug/llvm-cov | `#[ignore]` the measurement harnesses; budgets only strict in release (see Perf) and ratio-only in debug; debug renders default to cache `Verify` mode, so perf test forces `RenderCacheMode::On` | echo_latency, perf_render_frame, phase64_traffic_core, full_suite_battle_and_perf |
| FL-14 | fuzz tests irreproducible across OS | fixed-seed `common::Rng` (SplitMix64+xorshift64*), no extra deps | vt_fuzz_property, malformed_input_robustness |
| FL-15 | in-process env mutation (`set_var`) racing across threads | `SAFETY` comment + a file-local `ENV_LOCK` held by `sandbox()`; each test binary is a separate process | 26 files |
| FL-16 | tests that skip silently pass | `common::skip()` / `cfg_attr(..., ignore)` rule; `skips.txt` aggregates; three opt-in live tests still `return` silently (see quirks) | TEST_COVERAGE 8.4 |

Standing rules distilled: polling with a deadline (`wait_until`) instead of sleeps; serialise anything that mutates a process global; never assert on scheduler-dependent counts, only on bounds that slowness cannot violate; temp roots short and private; nothing reads the developer's profile.

### Architecture gate tests

| id | threshold / rule | enforced by | file |
|---|---|---|---|
| ARCH-R04 (file size) | every `src/**/*.rs` `<= 1200` lines (soft target 800-1000, hard backstop 1200). Current max 1196 (`src/pane/mod.rs`) | recursive `collect_rs_files` + `content.lines().count()` | `tests/session_lessons_and_regression_suite.rs::lesson_7_architectural_complexity_ceilings_and_file_line_budgets` AND duplicate in `tests/vt_worker_and_snapshot_seam.rs::no_vt100_ctt_types_appear_outside_src_vt` |
| ARCH-R01 (key handler) | `src/input/mod.rs` fn `pub fn handle_wm_key_event(` body `<= 80` lines (brace-depth counting from the signature line) | same lesson_7 test | tests/session_lessons_and_regression_suite.rs |
| agents_window size | `src/wm/agents_window.rs <= 1190` lines (stale: file is 764) | `window_file_size` | tests/phase51_panel_tiling.rs |
| VT engine isolation | the string `vt100_ctt` must not appear in any `src` file outside `src/vt/` | `no_vt100_ctt_types_appear_outside_src_vt` | tests/vt_worker_and_snapshot_seam.rs |
| layer DAG (pty) | non-comment code under `src/pty` must not contain `crate::vt`, `crate::pane`, `crate::wm`, `crate::ui`, `crate::api` | same test; repeated in phase64_layer_dag | vt_worker_and_snapshot_seam, phase64_layer_dag |
| layer DAG (vt) | `src/vt` must not contain `crate::pane`, `crate::wm`, `crate::ui`, `crate::api` | same | same |
| layer DAG (pane) | `src/pane` must not contain `crate::wm`, `crate::ui`, `crate::api`, `crate::config` | `traffic_is_not_imported_by_config_root_and_existing_dag_holds` | tests/phase64_layer_dag.rs |
| traffic leaf | every `crate::` path in `src/traffic/**` (>=7 files) must start with `crate::traffic`; `src/config/mod.rs` must not contain `crate::traffic` (conversion lives in `config/traffic.rs`) | `traffic_layer_is_a_leaf` | tests/phase64_layer_dag.rs |
| byte-boundary audit | `HOOK_MANIFEST` must have exactly 33 entries `(file, verbatim anchor, tap call, status)`; none Pending; each anchor must exist in the file; each Done tap (`.rx(`, `.tx(`, `observe`, `count_event`, `count_payload_rx`, `count_pty_less_tx`, or file-wide `Metered`/`CountingStdout`/`traffic_cell`/`input_tap`/`traffic_tap()`) must occur (non-file-wide taps within 40 lines of the anchor); any src file containing an I/O primitive (`try_clone_reader`, `take_writer`, `TcpStream::connect`, `UnixStream::connect`, `tokio::io::stdin`, `Stdio::piped`, `.accept()`) must be in `HOOK_MANIFEST` or `BOUNDARY_EXEMPT` (30 entries each with a non-empty reason) | `hook_manifest_anchors_are_valid`, `every_io_primitive_file_is_in_manifest_or_exempt`, `no_hook_is_pending`, `exemptions_carry_reasons`, `audit_rejects_unlisted_io_file` | tests/phase64_layer_dag.rs |
| ARCH-R01 (Action reachability) | every `Action` variant must be reachable: `every_action_is_reachable_from_keymap_colon_or_rpc` holds a hand-written sample list (`samples`, ~260 lines) and calls `assert_action_reachable`; `every_completion_entry_is_a_command_the_parser_recognises`; keymap tables round-trip through `colon_for` + `parse_colon_command` (>=10 seen) | inline | `src/action_tests.rs:298,308` (839 lines) |
| ARCH-R01 / UNI-R01 (palette parity) | every completion probe has a palette entry or a reasoned `PALETTE_EXCLUSIONS` row; every palette example head in catalog; every catalog command parses; every complete-arg palette entry parses OK | inline | `src/command_registry.rs:462,489,497,554`, `src/ui/help_catalog.rs:782` |
| ARCH-R02 (private fields) | NO test scans source. `WindowManager`/`CompositePane` fields stay private by Rust visibility (compiler-enforced); `remove_pane`/`submit_command` single entry points rely on `debug_assert!`s and review | none (compile error if made public and misused) | n/a |
| SEC secure_fs usage | no scanning test; only semgrep rule `bilterm-temp-path-outside-secure-fs` with baseline (stage `semgrep`, tier security); behaviour tests: `src/secure_fs.rs` (20 inline tests), tests/phase19_security_cli, phase55_daemon_lock_and_registry, editor_api_confinement, record_confinement, phase60_client_isolation_and_static_spa (SEC-R01 confinement) | semgrep + behaviour | see left |
| tmux safety | no `kill-session`, `kill-server`, `kill-window` string may appear in `src/tmux/*`, `src/wm/tmux_link.rs`, `tmux_io.rs`, `tmux_flow.rs`, `tmux_remote.rs`, `src/remote/mod.rs` | source scan | tests/tmux_link_transcripts.rs |
| menu strings | every `:wmode`, `:menu open`, `:keys` string literal in `src/ui/modals.rs`/`src/ui/menu_model.rs` must parse and lower to `Action::WindowMode|MenuOpen|Keys` | source scan | tests/phase63_keys_surface_parity.rs |
| MCP editor tool | `src/api/mcp.rs` must contain the literal `"bilterm_editor" => Some(Self::editor_method` | `include_str!` | tests/editor_surface_parity.rs |
| golden gate | 11 classic drawer goldens committed and clean, no pending .snap.new (re-bless allowed; content checked by drawer_classic_parity) | `scripts/check_classic_goldens.sh` | tests/snapshots/drawer_classic_parity__*.snap |
| doc coverage | verb lists in `src/pane/completion.rs` appear in user-guide chapters | the four `check_phase*_doc_coverage.sh` (manual) | scripts/ |
| clippy | `-D warnings` over all targets, plus `--features dos` for lib/bins | stages `clippy`, `dos` | scripts/verify.sh |

### Perf/latency budgets

| test | build | assertion / number | file |
|---|---|---|---|
| `performance_and_stress_benchmark_verifies_sub_millisecond_frame_and_rpc_budgets` | debug OK (runs in the normal gate) | 32 panes (mix of local splits, `spawn_ssh_pane` every 3rd, `connect_ssh_tmux` every 5th with one-link limit); VT throughput > 2.0 MB/s feeding 64 chunks of ~60 KB (about 3.84 MB) of ANSI/truecolor/OSC-133; average of 100 full 160x40 `RatatuiWorkspaceRenderer` frames < 16,000 us (render cache forced `On`); GUI surface produces quads; 1,000 `fleet.exec` JSON-RPC dispatches average < 5,000 us/call | tests/full_suite_battle_and_perf.rs |
| `perf_budgets_measured` | strict only in release; debug ratio-only | N=1,000,000, median of 5. Debug: `disabled <= 4*max(empty,0.25)+1 ns`, `enabled <= 20*max(disabled,0.25)+5 ns`. Release: disabled rx counter <= 2 ns (budget 1 ns), enabled <= 10 ns (budget 5), classify ground >= 1000 MB/s, classify escape-dense >= 300 MB/s, sample non-boundary <= 100 ns, boundary@256 <= 100 us, snapshot+group@256 <= 400 us; memory ceiling total <= 600,000 bytes | tests/phase64_traffic_core.rs (mod perf) |
| echo latency harness | `#[ignore]`, release | prints median/p95/min/max for 16 ms tick-polled vs wake-driven loop; only asserts echo within 5 s; idle gap before sample i = 20,000 + (i*3,700 mod 16,000) us | tests/echo_latency.rs |
| render frame harness | `#[ignore]`, release; `BILTERM_PERF_ITERS` default 200 | measurement only (no wall-clock assertion) | tests/perf_render_frame.rs |
| event-loop responsiveness | normal | PTY flood of `yes`: every input served within `<= 2` loop turns; draws `<= elapsed/FRAME_FLOOR + 1`; >= 100 flood wakes | tests/app_loop_wake.rs |
| agent.wait non-blocking | normal | wait completes < 3 s; unrelated `status` answered < 500 ms while pending; timeout returns >= 200 ms and < 2 s | tests/agent_wait_nonblocking.rs |
| checkpoint cost | normal | UI-thread cost of `checkpoint_now` < 5 ms; caller returns < 50 ms | tests/daemon_resilience_state.rs |
| bounded hostile input | normal | `OSC 1337;Canvas` sizes/counts/coords: each case < `BOUNDED` = 10 s; total sprite pixels budgeted (one 4000x4000 sprite fits, second rejected); VT untrusted output allocation < `payload.len()*8 + 4 MiB` | tests/hardening_canvas_bounds.rs, hardening_vt_untrusted_output.rs |
| malformed input | normal | each fuzz case < 60 s | tests/malformed_input_robustness.rs |
| attach reconnect | normal | reconnect < 10 s | tests/attach_a7.rs:311 |
| tmux transport | normal | pump < 1 s, one op < 300 ms | tests/phase51_1_transport.rs |
| frame pacing constants | n/a | 16 ms tick; `FRAME_FLOOR` = 8 ms minimum spacing between draws; `ECHO_GRACE` = 2 ms | src/app/pacing.rs |

### Appendix: per-file inventory (all 241 files)

Columns: file, area id (A01..A14, see area table), lines, tests (tokio count in parentheses), `#[ignore]` count, file-level cfg gate, purpose (first doc lines, or first test names when the file has no header).

| file | area | lines | tests (tokio) | ignored | file gate | purpose |
|---|---|---|---|---|---|---|
| tests/action_reachability.rs | A09 | 65 | 2 |  | cfg(unix) | Reachability of the Phase 66/67 control surface: every RPC method is dispatchable, and every mutating live-control RPC lowers to an existing Action applied through |
| tests/agent_echo_lock_parity.rs | A10 | 128 | 7 |  | cfg(unix) | agent.prompt, the mail nudge and :agent guide share one !ECHO LOCK rule: ECHO-off is a password prompt only when the program has not declared itself a TUI; a password line on the |
| tests/agent_guide.rs | A09 | 397 | 12 |  |  | Agent guide surfaces (AGUIDE-01): bilterm agents-md (+ --install), MCP initialize instructions and the bilterm://agents-md resource, the agent.guide RPC, :agent guide |
| tests/agent_wait_nonblocking.rs | A10 | 110 | 3(3) |  |  | agent.wait over the socket server must not block the request loop: a reply sent by another client during the wait completes it, and unrelated requests are answered while it is pending. |
| tests/agents_launch_affordances.rs | A10 | 124 | 7 |  |  | Launch affordances of the AGENT TRAFFIC window: :agents toggle, the Ctrl+Alt+A global chord and the top-menu entry (View > Agent Traffic). The Navigator footer button is covered in |
| tests/api_config_commands.rs | A08 | 151 | 6 |  |  | Phase 49-04: :get, :set, :config list/save, :state locally and over RPC/MCP, with the [api] allow_config_write gate. |
| tests/api_conformance.rs | A09 | 461 | 8(6) |  |  | Phase 49-07: table-driven API contract suite. The SAME requests are driven through every in-process transport (direct dispatch, JSON-RPC over TCP, HTTP /rpc, MCP tools/call) and |
| tests/api_error_paths.rs | A09 | 684 | 30(9) |  |  | Error-path coverage for the automation API: HTTP transport, JSON-RPC handlers, MCP tools, snapshot/session confinement and the JSON parser. |
| tests/api_http.rs | A09 | 197 | 8(7) |  |  | Loopback HTTP + SSE transport (bilterm --headless --http): auth, limits, origin checks, RPC parity, SSE. |
| tests/api_mcp_resources.rs | A09 | 321 | 13 |  |  | MCP resources (resources/list, resources/read) and JSON-RPC error codes. |
| tests/api_server_edges.rs | A09 | 168 | 11(7) |  |  | Edge cases for api/server.rs: listen-address validation and the token-gated JSON-RPC handshake. Sends each line and returns the replies read until the server closes or goes quiet. |
| tests/app_loop_wake.rs | A03 | 163 | 3(3) |  | cfg(unix) | RESP-01: the event loop is woken by PTY output, paces its redraws, and keeps servicing input while a pane floods. Drives the real App::run_loop headlessly (no host terminal). |
| tests/attach_a2.rs | A11 | 109 | 3 |  | cfg(unix) | P2 T-A2: attach listener on the session host (docs/plans/session-host-p2-attach.md). |
| tests/attach_a7.rs | A11 | 312 | 7(5) |  | cfg(unix) | P2 T-A7: bilterm attach client against a REAL --headless --host-ptys --attach host with a real shell pane, over the real unix socket (docs/plans/session-host-p2-attach.md). |
| tests/attach_kick.rs | A11 | 244 | 3(3) |  | cfg(unix) | attach.kick against a REAL --headless --host-ptys --attach host over the real sockets (docs/plans/session-host-p2-attach.md section 3): Bye{kicked}, exit code 4, registry updated, |
| tests/bilterm_live_driver_suite.rs | A14 | 804 | 7 |  |  | Comprehensive live & batch E2E test suite powered by BiltermLiveDriver. Helper to locate the Rename entry coordinate inside an open standalone context menu. |
| tests/browser_canvas_tui_and_url_edit.rs | A13 | 206 | 8 |  |  | TUI rasterization, prompt occlusion fix, and interactive URL bar editing for the browser canvas. |
| tests/browser_cdp_live.rs | A13 | 258 | 1 |  | cfg(unix) | Live end-to-end test of the browser canvas against a real headless Chrome (WEB-01..02). |
| tests/browser_gui_surface.rs | A13 | 91 | 2 |  |  | GUI path: the browser nav bar glyphs and the page texture must land where the cells are. |
| tests/browser_pane_close_isolation.rs | A13 | 159 | 3 |  | cfg(unix) | Closing a browser must never take down a neighbouring window (opt-in: real shells + real Chrome). |
| tests/clipboard_command_grammar.rs | A04 | 117 | 3 |  |  | :clipboard grammar end to end on a headless workspace: every verb and alias parses, executes through WindowManager::apply, and the workspace still renders afterwards; malformed arguments |
| tests/clipboard_image_paste.rs | A04 | 238 | 8 |  |  | Image paste (path delivery): deterministic headless tests with a mocked clipboard image source. |
| tests/common/mod.rs | A01 | 316 | 0 |  |  | Shared, platform-neutral test support (Linux / macOS / Windows, x86_64 / ARM64). |
| tests/composite_pane_snapshots.rs | A04 | 118 | 4 |  |  | (no header) tests e.g. snapshot_top_pinned_prompt_over_scrolling_output_canvas,snapshot_bottom_pinned_and_alternate_screen_auto_hide,snapshot_password_no_echo_lock_hides_prompt_and_protects_input |
| tests/config_commands_edge.rs | A08 | 418 | 17 |  |  | Edge cases for :get, :set, :config list/save, :appearance save and :state. Runs f with XDG_CONFIG_HOME/XDG_STATE_HOME pointing at a fresh temp dir (serialised). |
| tests/config_keys_and_cli_args.rs | A08 | 275 | 13 |  |  | Config loading / dotted keys and CLI argument parsing: the error paths and round trips that the feature suites do not pin (unknown keys, type errors, atomic failure, unreadable files, |
| tests/copy_off_clears_highlight.rs | A04 | 74 | 3 |  |  | :copy off/exit/clear/stop/close and :select off/clear must remove every canvas highlight source (selection, yank flash, copy cursor, search matches) and leave nothing to repaint. |
| tests/copy_paste_unicode.rs | A04 | 132 | 11 |  |  | Regression suite: copying a canvas selection (stream or 2D block) must reproduce the on-screen text exactly for non-ASCII content (accents, CJK, emoji, box drawing, combining |
| tests/daemon_floating_menu.rs | A11 | 380 | 11 |  |  | Integration tests for the floating DAEMON SUPERVISOR window (TUI render, hit-testing, keyboard/mouse routing, and the :daemon colon / top-menu entry points). |
| tests/daemon_lifecycle_and_pid_fix.rs | A11 | 172 | 7 |  | cfg(unix) | Daemon lifecycle regression tests: registry synthesis, non-zero PIDs, stop fallback. Serializes child spawning against tests that need a closed listener to refuse connections: |
| tests/daemon_ls_lock_record.rs | A11 | 17 | 1 |  |  | bilterm ls must list a daemon that holds a lock record even when it has no daemon-<name>.sock (the default-listener case). |
| tests/daemon_new.rs | A11 | 199 | 5 |  |  | Action::Daemon(New): one operation reached from the colon command, the Ctrl+X D C chord, the palette/menu, RPC, MCP, the daemon window (key, button, mouse) and the CLI. |
| tests/daemon_no_pty.rs | A11 | 132 | 5 |  | cfg(unix) | A daemon started without --host-ptys has model-only panes (no shell). Command-sending RPCs must say so instead of reporting success, host_ptys must be visible on every daemon-listing |
| tests/daemon_resilience_lifecycle.rs | A11 | 112 | 4 |  | cfg(unix) | Daemon lifecycle hardening: reaped children, zombie/PID-reuse-proof liveness, and a lockfile that is never unlinked (flock is the only source of truth). |
| tests/daemon_resilience_state.rs | A11 | 190 | 9 |  |  | Durable session state, checkpoints, crash recovery, reparent persistence and the shared RPC/colon session save path. |
| tests/daemon_restart_live.rs | A11 | 163 | 3 |  | cfg(unix) | bilterm daemon restart --live and daemon transfer against REAL daemon processes: the shell keeps its pid, the terminal keeps every byte, and the old process is gone. |
| tests/design_system_coverage.rs | A07 | 483 | 17 |  |  | Public-API coverage for the design system (bilterm::ui::design). |
| tests/dos_surface_parity.rs | A13 | 70 | 2 |  | cfg(feature = "dos") | D3a: surface parity for the DOS verbs (UNI-R01): one verb, one Action, reachable as colon command, palette entry, dos.* RPC and bilterm_dos MCP tool. Runs against an empty |
| tests/drawer_arrow_windows.rs | A06 | 272 | 12 |  |  | Arrow keys in the focused navigator drawer reach the window rows of every session, folded or not. |
| tests/drawer_behaviour_coverage.rs | A06 | 887 | 42 |  |  | Behavioural coverage for the slide-out drawer: docking/size/layout/visibility actions, horizontal-scroll keys, wheel/drag mouse handling and session reordering controls. |
| tests/drawer_classic_parity.rs | A06 | 250 | 11 |  |  | Phase 50-01: classic slide-out drawer parity goldens (FLT-01, D-02). |
| tests/drawer_keyboard_handover.rs | A06 | 533 | 14 |  |  | FOCUS-01 for the drawer: selecting a row hands the pane the keyboard in one step, the drawer stays open, arrows browse without jumping, Esc and a pane click release it, a press on the |
| tests/drawer_move_actions.rs | A06 | 156 | 5 |  |  | M3: window/session move Actions lower from every surface (colon, RPC, MCP, palette, drawer keys) to one WindowManager::apply path, and the drawer reflects the order immediately. |
| tests/drawer_stable_session_order.rs | A06 | 63 | 1 |  |  | Navigator drawer: switching / selecting a session must never reorder the session rows. |
| tests/echo_latency.rs | A03 | 157 | 3(3) | 4 | cfg(unix) | Echo-latency harness (#[ignore]: wall-clock measurements, never part of the CI gate). |
| tests/editor_api_confinement.rs | A13 | 121 | 6 |  |  | API callers may only read/write editor files under the editor's working directory (editor_path_denied, io::confine_to_root): .., absolute paths, symlinks and Windows |
| tests/editor_artifact_hardening.rs | A13 | 245 | 13 |  | cfg(unix) | EDIT-07 hardening: shared artifacts use compare-and-set on ContextBus, surface bus failures, sanitise bus-originated text, gate artifact/broadcast for API callers and canonicalise names. |
| tests/editor_menu.rs | A13 | 157 | 7 |  | cfg(unix) | Editor menu bar (MS-DOS EDIT style): keys, drop-down, dialog, parity with :editor menu. |
| tests/editor_surface_parity.rs | A13 | 398 | 11 |  | cfg(unix) | EDIT-01 / UNI-R01: the built-in editor and scratchpad are ordinary windows reachable from every surface: colon (:edit, :scratch, :editor ...), palette, key chord, editor.* RPC, |
| tests/focus_hold_detach_vt_fixes.rs | A02 | 143 | 8 |  |  | Regression tests for five audited defects: floating-window focus exclusivity (drawer open and pane raise), held ssh pane respawn, the stale client-detached latch, and a CSI ?1049l split |
| tests/font_scaling_and_dec_line_attrs.rs | A02 | 195 | 3 |  |  | (no header) tests e.g. ctrl_plus_minus_zero_colon_fontsize_and_rpc_scale_font_and_emit_osc50_passthrough,gui_workspace_renderer_scales_cells_svg_ppm_and_recalculates_pixel_window_grid,dec_decdwl_and_d |
| tests/full_suite_battle_and_perf.rs | A14 | 1055 | 7(1) |  |  | (no header) tests e.g. unit_exhaustively_covers_remote_profiles_fleet_selectors_and_snapshots,colon_command_parser_and_executor_cover_all_variants_and_error_branches,app_coordinator_input_modals_menub |
| tests/guard02_pane_transport.rs | A05 | 106 | 6 |  |  | GUARD-02: PaneTransport makes Local / Remote / None mutually exclusive (T-TRN-01). |
| tests/guard03_focus_isolation.rs | A05 | 204 | 11 |  |  | Phase 65 GUARD-03: a click on an inactive pane is consumed purely as focus+raise. Two side-by-side panes; returns (wm, inactive_left, active_right). |
| tests/gui_live_socket.rs | A11 | 58 | 1 |  | cfg(unix) | The native GUI windows run a synchronous loop and used to announce BILTERM_SOCKET to their panes without ever binding instances/<pid>.sock. GuiLive is what they now start and pump. |
| tests/hardening_canvas_bounds.rs | A02 | 442 | 6 |  |  | Regression tests: in-band OSC 1337;Canvas=<cmd> (untrusted pane output) must not be able to exhaust memory or hang the UI thread through canvas sizes, counts or coordinates. |
| tests/hardening_lifecycle.rs | A03 | 129 | 7 |  |  | Regression tests for process-lifecycle and crash-containment hardening. Item 1: a guard created before the TUI is entered (the panic-hook guard) must see, and be |
| tests/hardening_vt_untrusted_output.rs | A02 | 336 | 14 |  |  | Regression tests: bytes printed by a program in a pane are untrusted and must not be able to inject input, crash, hang, or exhaust memory through the VT scanner. |
| tests/high_res_pixel_and_ssh_canvas.rs | A02 | 387 | 7 |  |  | Integration tests for Phase 27: High-Resolution Anti-Aliased Pixel/GPU Canvas & Adaptive SSH/GUI Graphics Engine (CANV-02, SSH-GFX-01, CLI-GFX-01). |
| tests/input_modal_coverage.rs | A07 | 668 | 34 |  |  | Coverage for src/input/modal.rs: pane-level modal key handlers (unsafe paste, copy mode, hints, fuzzy search, history popup) and WindowManager modals (drawer, MCP console, exit |
| tests/input_modal_guards_coverage.rs | A07 | 542 | 30 |  |  | Coverage for src/input/modal.rs::handle_wm_modal_key: held exited shell, Ctrl+D / exit interception, exit-guard modal, Help, Inspector, Palette and Menubar. |
| tests/input_modal_wm_coverage.rs | A07 | 769 | 34 |  |  | Coverage for src/input/modal.rs::handle_wm_modal_key: slide-out drawer and MCP console (including its file browser). |
| tests/input_mouse_wm_coverage.rs | A07 | 843 | 46 |  |  | Behavioural coverage for src/input/mouse_wm.rs: pane frame buttons, border drags and modal move/resize/click handling (menubar, MCP, quick terminal and drawer live in the _panels file). |
| tests/input_mouse_wm_coverage_panels.rs | A07 | 548 | 29 |  |  | Second half of the mouse_wm.rs coverage: menubar drop-down, MCP console panel, quick terminal border and drawer buttons, all driven through handle_wm_mouse_event. |
| tests/itermcolors_and_paste_fixes.rs | A02 | 387 | 5 |  |  | (no header) tests e.g. palette_and_fuzzy_history_never_panic_on_iterm2colors_or_uppercase_unicode_queries,view_and_set_itermcolors_via_colon_commands_and_interactive_popup,paste_bindings_and_bracketed |
| tests/layout_profile_coverage.rs | A05 | 897 | 47 |  |  | Coverage for layout profiles (save/restore/arrange/switch/delete, corrupt files) and the SessionTree data structure (round trips, edge cases). |
| tests/layout_profiles_and_autosave.rs | A05 | 250 | 3 |  |  | (no header) tests e.g. layout_autosave_is_enabled_by_default_and_can_be_toggled_off_and_on,multiple_layout_profiles_dynamic_switching_and_active_default_selection,mid_flight_auto_arrange_and_position_ |
| tests/linux_fkeys_and_key_routing.rs | A07 | 647 | 9 |  |  | Regression and full-matrix tests for <F7>, F1..F12 / special key routing, and ScriptStudio window controls across normal mode, ALT_SCREEN, RawPtyPassthrough, |
| tests/linux_session_regression_and_gui_scaling.rs | A14 | 448 | 6 |  |  | Comprehensive regression & integration suite sourced from the Linux engineering session (v1.12.0+). |
| tests/live_daemon_detach_attach.rs | A11 | 218 | 3 |  | cfg_attr(not(unix), allow(unused_imports)) | Phase 35 (DAEM-03, DAEM-04) Verification Suite: Live Background OS Process Daemonization for :detach / bilterm attach. |
| tests/live_driver_support/mod.rs | A01 | 504 | 0 |  |  | Multi-mode BiltermLiveDriver harness for live interactive TUI, GUI framebuffer, subprocess MCP/CLI/JSON-RPC, and .bt/.toml batch scripting tests. |
| tests/malformed_input_robustness.rs | A09 | 448 | 13 |  |  | Parsers and protocol handlers fed malformed, hostile and randomly mutated input. |
| tests/mcp_interactive_navigation.rs | A09 | 115 | 2 |  |  | Phase 36 (MCP-03): Interactive Mouse & Keyboard Navigation + Live Telemetry in :mcp Console Window. |
| tests/mcp_list_edge_status.rs | A09 | 47 | 2 |  |  | J/K on a session node at the edge of the MCP list must say so (7d41e69). |
| tests/menubar_mouse_and_leader_m.rs | A07 | 106 | 2 |  |  | (no header) tests e.g. leader_m_opens_menu_across_all_profiles,menubar_dropdown_click_over_drawer_executes_menu_action_not_drawer |
| tests/multi_daemon_cli.rs | A11 | 200 | 2 |  | cfg(unix) | Multi-daemon support: several named daemons coexist in one runtime dir, each on its own socket, and are listed / targeted / stopped by name from the CLI. |
| tests/navigator_two_line_rows.rs | A06 | 197 | 9 |  |  | Navigator drawer two-line pane rows: config, :drawer rows, layout, hit-testing, scrolling. Points the config/state dirs at an empty temp dir (once per process) so saved sessions of the |
| tests/p4_c1_supervisor.rs | A11 | 216 | 6 |  |  | P4 / C1: supervisor restart policy, registry back-compat and daemon list surface parity. |
| tests/p4_c2_limits.rs | A11 | 189 | 5 |  |  | P4 / C2 + C3: memory limits (the watchdog test runs on Linux and macOS; scope test is Linux). Surface parity for --memory-max/--memory-high, and live tests that a hog host is killed under a small limi |
| tests/p4_c4_windows_job.rs | A11 | 59 | 2 |  | cfg(windows) | P4 / C4 live Windows Job Object checks: the memory limit stops a hog and the guard kills its process tree on drop. Windows only. |
| tests/pane_mail_envelope.rs | A04 | 116 | 5 |  | cfg(unix) | Pane-mail envelope: RPC/MCP/CLI/colon parity, local typing exemption, and rendering. |
| tests/pane_typography_coverage.rs | A04 | 413 | 21 |  |  | Coverage for pane::typography: resolution names, px-per-cell, font presets and :font commands. |
| tests/panel_dock.rs | A05 | 107 | 2 |  |  | Panel dock integration tests: traffic window move un-docks and clamps full workspace, and :arrange preserves the no-room notice when panels cannot fit. |
| tests/panel_pin_scale.rs | A05 | 144 | 9 |  |  | Pinning and scaling for the MCP console and the slide-out drawer. |
| tests/perf_render_frame.rs | A03 | 169 | 1 | 2 |  | Frame-time measurement harness for the workspace renderer (responsiveness 3b). |
| tests/phase19_security_cli.rs | A08 | 269 | 7 |  |  | (no header) tests e.g. headless_refuses_non_loopback_without_allow_remote,headless_allow_remote_requires_token_file,help_and_completions_list_new_flags |
| tests/phase2_prompt_ergonomics.rs | A04 | 84 | 3 |  |  | (no header) tests e.g. snapshot_multiline_syntax_highlighted_prompt,snapshot_fuzzy_history_search_prompt,snapshot_osc133_command_block_jump_oia |
| tests/phase3_window_manager.rs | A05 | 137 | 4 |  |  | (no header) tests e.g. snapshot_hv_composite_splits,snapshot_z_order_stacked_cascade_and_deck_shuffle,snapshot_guake_quick_terminal_overlay |
| tests/phase46_display_modes.rs | A07 | 381 | 22 |  |  | (no header) tests e.g. legacy_ignores_display_mode_completely,obsidian_zen_shows_only_focused_pane_unframed,obsidian_zen_bottom_row_shows_only_notice |
| tests/phase4_retro_aesthetics.rs | A07 | 87 | 2 |  |  | (no header) tests e.g. snapshot_borland_turbo_vision_shadows_and_fkey_bar,snapshot_ibm_3279_amber_cp437_crosshair_hollow_caret |
| tests/phase50_1_api.rs | A10 | 231 | 12 |  |  | Phase 50.1-13: find.* RPC and the bilterm_find MCP tool (FND-R04, UNI-R01 API leg). Every row carries source (D-U3) and every envelope a numeric masked (D-U2). |
| tests/phase50_1_capture.rs | A10 | 300 | 12 |  |  | Phase 50.1-10: command capture (pane outbox -> tick -> ring -> History rows), redaction, bounds, host/cwd rules and exit-code join. Headless only. |
| tests/phase50_1_e2e.rs | A10 | 473 | 7 |  |  | Phase 50.1-15: end-to-end proof of D-U2 (secrets), D-U3 (sources), FND-R03 (ssh/tmux), the bounds, and that Find never executes text. Everything runs in tempdirs (config.session_dir, |
| tests/phase50_1_find_input.rs | A10 | 384 | 13 |  |  | Phase 50.1-08: key and mouse handling of the Find window. Every gesture lowers to Action::Find(..) and equals its :finder colon twin (UNI-R01, ARCH-R01). |
| tests/phase50_1_find_ops.rs | A10 | 382 | 17 |  |  | Phase 50.1-12: result-aware FindOp execution (open, re-rank, kind switching, jump/prefill). Headless only; saved and log rows are injected with set_find_results because the disk |
| tests/phase50_1_find_seam.rs | A10 | 419 | 12 |  |  | Phase 50.1-01 seam: :find agent/session/history and :finder ... lower to Action::Find, open a rendered Modal::Find; legacy :find <text> / :search parsing is unchanged (D-U1). |
| tests/phase50_1_find_ui.rs | A10 | 437 | 17 |  |  | Phase 50.1-07: the Find window result list, tab chips, source tags, footer and masked count (FND-R02, D-U2, D-U3), drawn on a Buffer shared by the TUI and the GUI surface. |
| tests/phase50_1_parity.rs | A08 | 539 | 7 |  |  | Phase 50.1-15: UNI-R01 parity across mouse, key, colon, palette, menu, RPC and MCP for every Find capability of 50.1-CONTRACT.md section 6, plus the D-U1 legacy regression and the GUI |
| tests/phase50_1_rank.rs | A10 | 152 | 11 |  |  | Phase 50.1-04: shared fuzzy ranker (registry::rank::search): group order, scoring, highlights, bounds, and ranking parity with the command palette. |
| tests/phase50_1_redact.rs | A10 | 188 | 4 |  |  | Phase 50.1-02 (D-U2): pane::redact::classify positive/negative tables and hostile-input guards. Secret shapes follow 50.1-CONTRACT.md section 9. No test prints a command on success. |
| tests/phase50_1_registry.rs | A10 | 208 | 10 |  |  | Phase 50.1-03: live half of the registry (agents, panes, active session). Headless only. |
| tests/phase50_1_remote.rs | A12 | 184 | 11 |  |  | Phase 50.1-06: SSH, ssh-tmux and tmux -CC bridge panes classify into TransportInfo (FND-R03). No live ssh or tmux is used: SSH panes are headless, tmux uses from_channels. |
| tests/phase50_1_saved.rs | A10 | 380 | 15 |  |  | Phase 50.1-11: disk half of the registry (saved sessions, history.log) in tempdirs. |
| tests/phase50_1_surfaces.rs | A10 | 231 | 11 |  |  | Phase 50.1-09: discoverability surfaces for the Find window. |
| tests/phase50_agent_state.rs | A10 | 350 | 19 |  |  | Phase 50-03: per-pane agent state (FLT-01, D-03). state_ tests use synthetic Instants only. Two panes; pane 1 is unfocused (pane 2, the new split, holds focus). |
| tests/phase50_agents_nonmodal.rs | A10 | 465 | 17 |  |  | Agents window follow-ups: the window is a normal, non-modal window (keys follow focus, clicks on other panes pass through), graph edges glow with recent communication, and the communication |
| tests/phase50_agents_window.rs | A10 | 2507 | 70 |  |  | Phase 50-07: AGENT TRAFFIC zoom window (FLT-01, FLT-02). window_ = tracer slice, layout_ = graph placement, graph_ = selection model, render_ = frame output. |
| tests/phase50_gui_render.rs | A10 | 450 | 15 |  |  | Phase 50-11: GUI rendering of the agents graph and Navigator state icons (FLT-01, FLT-03, D-10, D-05). render_gui_ tests run on GuiFrameSurface; the cell glyph list proves labels stay crisp on top. |
| tests/phase50_gui_runtime.rs | A10 | 154 | 7 |  |  | Phase 50-13: shared GUI wheel routing and X11 modifier mapping (FLT-01 SC4, D-07). gui_runtime_ tests exercise the pure routing used by the real X11 runner on a GUI-surface WM. |
| tests/phase50_navigator_drawer.rs | A06 | 2307 | 93 |  |  | Phase 50-02: navigator-style drawer tree (FLT-01, D-02). style_ = config seam, tree_ = row model + renderer. Two-pane fixture with explicit OSC 2 titles. |
| tests/phase50_traffic.rs | A10 | 236 | 11 |  |  | Phase 50-05: agent traffic bus (FLT-02, D-01). bus_ tests use synthetic Instants only. |
| tests/phase51_1_api.rs | A12 | 414 | 12(1) |  |  | Phase 51.1-11: the remote.link RPC method and the bilterm_remote_link MCP tool (UNI-R01 API leg), plus honest remote.connect_* results. Every named request must equal the colon path |
| tests/phase51_1_bridge.rs | A12 | 353 | 19 |  |  | Phase 51.1-05: the tmux -CC bridge hardened for a remote session (PST-02). Headless: the transport is TmuxControlSubprocess::from_channels, no ssh or tmux is ever started. |
| tests/phase51_1_catalog.rs | A12 | 360 | 9 |  |  | Phase 51.1-09: Palette, completion, help and top menu bar entries for persistent SSH-tmux links (UNI-R01). |
| tests/phase51_1_e2e.rs | A12 | 721 | 5 |  |  | Phase 51.1-15: End-to-end drop/reconnect/hydrate/hold scenarios and deterministic-LCG control stream fuzz (PST-01, PST-02, PST-03, PST-04). |
| tests/phase51_1_hold.rs | A12 | 376 | 12 |  |  | Phase 51.1 Plan 07: Pane hold + exit-guard banner integration tests (PST-03, PST-04). |
| tests/phase51_1_hydrate.rs | A12 | 286 | 18 |  |  | Phase 51.1-06: reply correlation (FIFO), attach hydrate planning and capture rendering. Pure logic only; no tmux, no WindowManager, no clock. |
| tests/phase51_1_input.rs | A12 | 354 | 12 |  |  | Phase 51.1-10: the key and mouse paths of the tmux link banner (UNI-R01), GUI and TUI through the shared handlers, plus the proofs that the global link chords lower to actions and that the |
| tests/phase51_1_io.rs | A12 | 987 | 22 |  |  | Phase 51.1-13: I/O pumps (pump_tmux_input, pump_tmux_outbound, pump_tmux_replies), outbound greeting gate, send-keys -H chunking, capture-pane hydrate, window closure |
| tests/phase51_1_labels.rs | A12 | 289 | 9 |  |  | Phase 51.1-08: Honest restore labels, honest drawer badges, and honest registry metadata (PST-03, FND-R03). |
| tests/phase51_1_link.rs | A12 | 827 | 20 |  |  | Phase 51.1-12: persistent SSH + tmux link lifecycle, reconnect supervisor, banners and summary. Fake clock only: every test uses WindowManager::new_headless, TmuxControlSubprocess::from_channels, |
| tests/phase51_1_link_seam.rs | A12 | 475 | 17 |  |  | Phase 51.1-01: honest :ssh-tmux, the headless tracer through every layer, the Action::RemoteLink family and the shared seam skeletons. No ssh or tmux is ever started: |
| tests/phase51_1_reconnect.rs | A12 | 708 | 20 |  |  | Phase 51.1-04: the pure reconnect brain. Fake clock only: every call passes now_ms, nothing sleeps and no process is started. |
| tests/phase51_1_ssh_argv.rs | A12 | 215 | 9 |  |  | Tests for Phase 51.1 persistent SSH argv builder, remote options, and redaction (PST-01, PST-04). |
| tests/phase51_1_tracing.rs | A12 | 382 | 4 |  |  | Phase 51.1-15: Tracing contract verification (51.1-CONTRACT.md section 11, PST-04). |
| tests/phase51_1_transport.rs | A12 | 411 | 20 |  |  | Phase 51.1 plan 03: control-line splitter and PTY-backed link driver. No ssh and no tmux are started; PTY tests run /bin/sh only (unix). |
| tests/phase51_1_uniformity.rs | A12 | 933 | 6 |  |  | Phase 51.1-15: UNI-R01 surface parity matrix for persistent SSH + tmux links. |
| tests/phase51_2_command_window.rs | A07 | 371 | 13 |  |  | Phase 51.2-02: Pinnable COMMAND PALETTE first-class window (WIN-02). |
| tests/phase51_2_fonts_window.rs | A07 | 341 | 14 |  |  | Comprehensive test suite for Plan 51.2-01: First-Class FONTS Window (WIN-01). |
| tests/phase51_2_script_studio.rs | A07 | 497 | 15 |  |  | Plan 51.2-03: SCRIPT STUDIO window test suite (WIN-03). |
| tests/phase51_agents_list_cmd.rs | A10 | 387 | 10 |  |  | Phase 51-08: :agents list executor (status + structured data), grammar hardening / fuzz and the menu-bar mouse path for the list, demo, stop demo and tile-all entries (UIT-03, UNI-R01). |
| tests/phase51_agents_list_core.rs | A10 | 401 | 14 |  |  | Phase 51-05: behavior of the AGENTS list window (D-03): rows, filter, selection, scroll, jump, zoom, pin, scale, dock flag, geometry ops and live refresh. Every test applies an |
| tests/phase51_agents_list_input.rs | A10 | 620 | 16 |  |  | Phase 51-07: keys and mouse of the AGENTS list window (UIT-03) and the demo leader chords (UIT-01). Every gesture lowers to Action::AgentsList(..) through WindowManager::apply |
| tests/phase51_agents_list_render.rs | A10 | 484 | 13 |  |  | Phase 51-06: rendering of the AGENTS list window (UIT-03). render_ tests cover the TUI cell path (explicit text and style assertions, no snapshots) and the GUI scaled-panel path. |
| tests/phase51_api_parity.rs | A08 | 418 | 12(1) |  |  | Phase 51-10: agents.list / agents.demo named RPC methods and the bilterm_agents_list / bilterm_agents_demo MCP tools (UNI-R01 API leg). Every named request must equal the colon |
| tests/phase51_demo_stop.rs | A10 | 299 | 16 |  |  | Phase 51-03 (UIT-01, D-01): :agents demo stop undoes exactly what :agents demo created. primitive_ tests cover the bus and topology removal primitives. |
| tests/phase51_integration.rs | A10 | 378 | 10 |  |  | Phase 51 cross-plan integration: the AGENTS list keys and mouse driven through the real input path (handle_wm_key_event / handle_wm_mouse_event -> Action -> WindowManager::apply) with |
| tests/phase51_palette_parity.rs | A08 | 242 | 7 |  |  | Phase 51-04: palette parity (UIT-02). The probe sweep itself lives in src/command_registry.rs (it needs crate-private tables); this file holds the behaviour |
| tests/phase51_panel_tiling.rs | A05 | 371 | 18 |  |  | Phase 51-09 (UIT-04, D-04): the :arrange family docks the agents list, the AGENT TRAFFIC window and the MCP console beside the panes; with no panel open the output is unchanged. |
| tests/phase51_seams.rs | A10 | 348 | 10 |  |  | Phase 51-02: frozen geometry/hit contract of the AGENTS list window (D-03) and the identity hooks for tiling (D-04) and demo state (D-01). Cells in hit_table are computed by hand from |
| tests/phase51_tracer.rs | A10 | 201 | 10 |  |  | Phase 51-01: tracer slice and frozen command contract for the AGENTS list window (UIT-03) and :agents demo stop (UIT-01). list_tracer = parse -> Action -> apply -> state -> render, |
| tests/phase51_uniformity.rs | A08 | 572 | 12 |  |  | Phase 51-12: UNI-R01 parity matrix. Every Phase 51 capability is driven from identical headless fixtures through every surface it has (colon, wm.command, key, mouse, palette entry by key and |
| tests/phase51_uniformity_support/mod.rs | A01 | 763 | 0 |  |  | Everything a capability can change that a user (or an automation client) can observe. Ctrl+click: selects the row without jumping (FOCUS-01: a plain click selects and jumps). |
| tests/phase52_agent_messaging.rs | A10 | 725 | 17 |  |  | Phase 52 Integration Test Suite: Agent-to-Agent Messaging & Coordination (AGT-01..03). |
| tests/phase53_parity.rs | A05 | 383 | 8 |  |  | Phase 53 Wave 3 test suite: Surface Uniformity Parity (SES-05, UNI-R01). |
| tests/phase53_seam.rs | A05 | 397 | 6 |  |  | Phase 53 Wave 1 seam test: grammar parsing, serialization, name validation, tab completion, and Action dispatch (SES-01..05, UNI-R01). |
| tests/phase53_window_manage.rs | A05 | 521 | 19 |  |  | Phase 53 Wave 2 test suite: Move, Rename, Multi-Select, Bulk Actions, Undo & Persistence (SES-01..04). |
| tests/phase54_drag_drop_parity.rs | A05 | 184 | 4 |  |  | Surface Parity, Drag-and-Drop & Keyboard Workflow Tests (Phase 54, VIEW-03, VIEW-04, UNI-R01). |
| tests/phase54_packing_layout.rs | A05 | 263 | 6 |  |  | Tests for pure deterministic 2D treemap session packing layout (Phase 54, VIEW-01). |
| tests/phase54_session_map_render.rs | A05 | 149 | 4 |  |  | Tests for Non-Modal SESSION MAP Window & Dual Rendering (Phase 54, VIEW-02). |
| tests/phase55_daemon_lifecycle.rs | A11 | 196 | 5 |  |  | Phase 55 Wave 2 Test Suite: Daemon Lifecycle, RPC, MCP, Colon Commands, and Version Handshake (DAEM-05, DAEM-07, DAEM-08). |
| tests/phase55_daemon_lock_and_registry.rs | A11 | 187 | 4 |  |  | Phase 55 Wave 1 Test Suite: Singleton Lock, Stale-Lock Recovery, and Daemon Registry (DAEM-05, DAEM-06, SEC-R01..03). |
| tests/phase55_daemon_parity.rs | A11 | 231 | 2 |  |  | Phase 55 Wave 3 Test Suite: Surface Uniformity Parity Matrix (DAEM-07, UNI-R01). |
| tests/phase56_drawer_preview_render.rs | A06 | 101 | 2 |  |  | (no header) tests e.g. preview_renders_occluded_and_minimized_window_live_output_canvas,preview_renders_live_background_session_and_saved_session_snapshot_card |
| tests/phase56_drawer_preview_state.rs | A06 | 161 | 3 |  |  | (no header) tests e.g. colon_parse_drawer_preview_and_peek_aliases,drawer_preview_geometry_respects_all_dock_edges_without_mutating_split_tree,drawer_preview_resolves_active_pane_background_pane_and_s |
| tests/phase56_drawer_preview_uniformity.rs | A06 | 148 | 3 |  |  | (no header) tests e.g. keyboard_drawer_v_scroll_enter_esc_and_global_chords_work_uniformly,mouse_click_inside_preview_commits_focus_and_close_badge_dismisses,rpc_drawer_preview_and_mcp_bilterm_drawer_ |
| tests/phase57_clipboard_paste_and_viewer.rs | A04 | 414 | 4 |  |  | Phase 57 integration test suite: - CLIP-01: Smart Ctrl+V paste in RawPtyPassthrough / ALT_SCREEN (Herdr / Claude Code fix), |
| tests/phase58_stt_module_and_providers.rs | A13 | 341 | 11(4) |  |  | Phase 58 Wave 1 Integration Tests: STT Subsystem & Local AI Providers (STT-01, STT-02, STT-03). |
| tests/phase58_stt_wm_and_surface_parity.rs | A13 | 298 | 5 |  |  | Surface Uniformity and Prompt Staging Test Suite for STT (STT-01..03, UNI-R01, ARCH-R01..02). |
| tests/phase59_browser_canvas.rs | A13 | 203 | 4 |  |  | Integration and surface uniformity tests for Chrome Engine Web Browser Canvas (WEB-01..02, UNI-R01). |
| tests/phase59_video_canvas.rs | A13 | 207 | 4 |  |  | Integration and surface uniformity tests for Video Player Canvas (VID-01..02, UNI-R01). |
| tests/phase5_tmux_and_platform.rs | A05 | 145 | 3 |  |  | (no header) tests e.g. cross_platform_shell_resolution_linux_macos_and_windows,tmux_control_mode_events_and_dcs_passthrough_end_to_end,end_to_end_colon_commands_and_keyboard_chords_across_window_manag |
| tests/phase60_client_isolation_and_static_spa.rs | A09 | 252 | 5(5) |  |  | Phase 60 Wave 2 (WEB-FE-03, WEB-FE-04, UNI-R01): per-client view isolation, --web-dir static hosting under SEC-R01 confinement with SPA fallback, --cors-origin, and one web-surface |
| tests/phase60_ws_and_view_model.rs | A09 | 203 | 5(5) |  |  | Phase 60 Wave 1 (WEB-FE-01, WEB-FE-02): design-token CSS export, extended health, the workspace.view_model RPC + /api/* adapters, the RFC 6455 /ws bridge and output seq/resume. |
| tests/phase61_drawer_rows.rs | A06 | 350 | 8 |  |  | (no header) tests e.g. config_default_is_auto_and_toml_overrides,setter_writes_style_owned_field,layout_step_two_in_legacy_look |
| tests/phase61_window_state_preserved.rs | A04 | 354 | 6 |  |  | Phase 61-03 (FIX-03): Per-window prompt mode/anchor, raw passthrough, Vi copy mode, prompt text, and scrollback offset preservation across focus switches, layout changes, |
| tests/phase61_zoom_follows_focus.rs | A05 | 245 | 8 |  |  | Phase 61-02 regression suite: zoom follows focus and toggle_zoom is a true toggle. |
| tests/phase62_copy_mode_ergonomics.rs | A04 | 338 | 15 |  |  | Headless regression suite for Phase 62 Copy Mode Ergonomics (COPY-02). |
| tests/phase62_nested_tui_copy.rs | A04 | 610 | 15 |  |  | Phase 62 Wave 1 integration tests: Nested TUI copy fix (COPY-01). |
| tests/phase63_key_profiles.rs | A07 | 477 | 16 |  |  | Phase 63-01: platform-aware key model (KEY-02, KEY-03). |
| tests/phase63_keys_surface_parity.rs | A07 | 469 | 14 |  |  | Phase 63-03: key-conflict engine and UNI-R01 parity for the keyboard surface (KEY-02). |
| tests/phase63_window_mode_and_menu.rs | A07 | 614 | 30 |  |  | Phase 63-02: sticky Window mode, which-key overlay and the keyboard menu bar (KEY-01, KEY-02, KEY-03). Everything is headless; every OS/surface path runs from one machine. |
| tests/phase64_layer_dag.rs | A10 | 233 | 7 | 1 |  | Phase 64 layer-DAG and byte-boundary audit fixtures (TMON-05, TRAFFIC-INV-01). (file, verbatim anchor, tap call that must appear in the file once Done, status). |
| tests/phase64_traffic_core.rs | A10 | 217 | 8 |  |  | Phase 64 core: WindowManager seam, headless injection, perf budgets (TMON-01/02/05). |
| tests/phase64_traffic_hooks.rs | A10 | 472 | 19(6) |  |  | Phase 64-02 (TMON-01, TMON-02, TMON-05): per-hook byte-boundary tests with real PTYs, in-memory streams and loopback sockets; conservation on the real WindowManager. |
| tests/phase64_traffic_surfaces.rs | A10 | 275 | 9 |  |  | Phase 64-03 (TMON-04, UNI-R01): every surface reaches the same Action::TrafficMonitor / state. |
| tests/phase64_traffic_window.rs | A10 | 342 | 13 |  |  | Phase 64-03: TRAFFIC MONITOR window state, geometry, dock, scale and deterministic rendering. Mirrors SyntheticTraffic::scenario_mixed on the window manager's own meter. |
| tests/phase66_67_live_agent_control.rs | A10 | 544 | 22(2) |  | cfg(unix) | Phase 66 (LIVE-01..03) and Phase 67 (HERDR-01..03): always-on foreground RPC socket, child env injection, multi-instance discovery, selector resolution, smart prompt injection, and the |
| tests/phase68_69_surface_parity.rs | A10 | 373 | 11 |  | cfg(unix) | Phase 68/69 UNI-R01: the context bus, prompt queue, approve/deny and swarm capabilities lower to the SAME Action from the colon command, the command palette, the menu model and JSON-RPC, |
| tests/phase68_context_bus_and_queue.rs | A10 | 330 | 23 |  |  | (no header) tests e.g. bus_set_get_overwrite,bus_delete_and_tombstone,bus_list_prefix_sorted |
| tests/phase69_worktree_swarm_and_dag.rs | A10 | 426 | 19 |  |  | Phase 69 (SWARM-01..04) tests. |
| tests/phase70_agent_swarm_parity.rs | A10 | 1030 | 3 |  |  | Phase 70 HUD-04 (UNI-R01): the agent / swarm parity matrix. |
| tests/phase70_hud_wiring.rs | A10 | 828 | 16 |  |  | Phase 70 wiring tests (HUD-01..03): the Mission Control HUD, the read-only turn replay view and the watchdog, driven through WindowManager::apply(Action) on headless workspaces. |
| tests/phase70_mission_control_and_replay.rs | A10 | 792 | 46 |  |  | Phase 70 integration tests: HUD-01 mission control, HUD-02 replay, HUD-03 watchdog. |
| tests/phase70_swarm_hud.rs | A10 | 88 | 1 |  |  | Phase 70 HUD x Phase 69 swarm: node/state/wave/retries on tiles and in JSON, real worktree diff. |
| tests/phase71_badge_golden.rs | A07 | 22 | 1 |  |  | Phase 71: golden for the compact coordinate badge on two stacked windows. |
| tests/phase71_coords_surfaces.rs | A10 | 83 | 4 |  |  | Phase 71 (UNI-R01): bilterm_coords_* MCP tools and bilterm coords CLI lower to coords.* RPC. |
| tests/phase71_hierarchical_coordinates.rs | A10 | 555 | 47 |  |  | Phase 71 COORD: hierarchical 5-tuple coordinates D:(W,S,Y,P). |
| tests/pty_handover.rs | A03 | 289 | 9 |  | cfg(unix) | H1 prerequisites for live handover: pollable reader, release(), fd export/adopt. Reads whatever is currently readable on fd within wait (used to inspect the PTY directly). |
| tests/pty_lifecycle.rs | A03 | 65 | 1(1) |  |  | (no header) tests e.g.  |
| tests/pty_writer_thread.rs | A03 | 200 | 7 |  | cfg(unix) | RESP-01: PTY writes never block the caller; real-PTY evidence for the writer thread. |
| tests/record_confinement.rs | A13 | 85 | 4 |  |  | :record pane <path> honours automation confinement and writes recordings safely. |
| tests/remote_origin_badge.rs | A04 | 74 | 3 |  | cfg(unix) | Remote-origin badge: RPC/MCP/CLI/colon parity and rendering (title, ascii pack). |
| tests/render_cache_equivalence.rs | A04 | 172 | 3 |  |  | The render cache must never change a frame: for a sequence of workspace states, a frame drawn with the cache on (cold, warming and hot) and in self-checking Verify mode equals the frame |
| tests/render_fixture/mod.rs | A01 | 76 | 0 | 1 |  | Shared headless render fixture: a realistic multi-pane workspace with coloured output. Used by the render-cache equivalence tests and by the #[ignore]d frame-time harness. |
| tests/render_incremental_wide.rs | A04 | 125 | 1 |  |  | Incremental host-terminal output must equal a full repaint: frames are fed through ratatui's Buffer::diff into a model terminal (wide glyphs cover two columns, a write into either half |
| tests/repaint_surfaces.rs | A04 | 81 | 4 |  |  | Action::Repaint surface parity (UNI-R01) and draw-loop invalidation: one action reachable as colon command (:repaint / :redraw), leader key, palette entry, ui.repaint RPC, bilterm |
| tests/session_end_keeps_app.rs | A05 | 287 | 12 |  |  | Ending a session must not end bilterm while another session exists. |
| tests/session_find.rs | A05 | 196 | 9 |  |  | Session find (:find --pid ... , :find-<act>): OS-attribute location of panes and actions on the matches, through every surface (colon, RPC, MCP, CLI, key) lowering to one Action. |
| tests/session_host_p1.rs | A11 | 135 | 4 |  | cfg(unix) | P1 session host (docs/plans/session-host-architecture.md): opt-in PTY-owning headless daemon. Real daemon process: state file appears, is inspectable as live, is removed on SIGTERM; after |
| tests/session_keep_empty.rs | A05 | 255 | 12 |  |  | :session on-empty keep: a session whose last window exits or is closed stays open, empty. Pins both modes (end is the headless default, keep-last the interactive one), the empty canvas, switching to a |
| tests/session_keep_last.rs | A05 | 115 | 7 |  |  | session_on_empty = keep-last (interactive default): the last window of the ONLY session exiting keeps bilterm alive with an empty session; explicit quit/kill and end still quit. |
| tests/session_lessons_and_regression_suite.rs | A14 | 416 | 7 |  |  | Session Introspection & Regression Test Suite (docs/LESSONS_LEARNED.md). |
| tests/session_move_saved_target.rs | A05 | 109 | 4 |  |  | Moving a window into a session that exists only on disk must keep that session's windows (drawer plan R3) and must be atomic: on failure the source session is untouched. |
| tests/session_order_model.rs | A05 | 158 | 5 |  |  | M2: one authoritative session order plus per-session window order, shared by the drawer, :session list and every mutation. No operation may reorder rows by itself. |
| tests/session_switch_keeps_panes.rs | A05 | 308 | 12 |  |  | Leaving a session must never end the programs running in it. |
| tests/session_transfer.rs | A11 | 331 | 8 |  | cfg(unix) | Live session transfer between two session hosts (unix): same child pid, no output lost or duplicated, terminal state preserved, and rollback leaves the old session working. |
| tests/side_window_focus.rs | A05 | 437 | 16 |  |  | FOCUS-01: keyboard capture and focus of the side windows. |
| tests/signalable_pid_invariants.rs | A03 | 232 | 12 |  | cfg_attr(not(unix), allow(unused_imports)) | Comprehensive unit tests for SignalablePid invariants (DAEM-05, SEC-R01..03). |
| tests/slide_out_drawer_and_telemetry.rs | A06 | 1100 | 10 |  |  | (no header) tests e.g. drawer_supports_all_four_edges_and_visibility_modes_including_autohide_triggers,drawer_overlay_mode_preserves_pty_size_while_push_mode_reflows_workspace_panes,drawer_telemetry_r |
| tests/smoke_binary_per_os.rs | A14 | 366 | 11 |  |  | Per-OS product smoke test: launches the real bilterm binary headlessly on every CI cell (Linux / macOS / Windows, x86_64 / ARM64) so each cell proves the product *starts*, not merely |
| tests/smooth_and_mainframe_page_scrolling.rs | A04 | 393 | 5 |  |  | Integration tests for Phase 29 (SCRL-01, SCRL-02): Smooth Scrolling by Default & Mainframe/Timeshare Block/Page-Mode Scroller. |
| tests/speech_surface.rs | A13 | 140 | 6 |  |  | Surface uniformity and non-blocking behaviour for the retro text-to-speech feature (TTS-01, UNI-R01, ARCH-R01): :say, speech.* RPC and the bilterm_speech MCP tool all |
| tests/ssh_tmux_tdd_regression.rs | A12 | 363 | 7 |  |  | Red-phase TDD regression suite for :ssh-tmux (fix/ssh-tmux-complete). |
| tests/status_message_visibility.rs | A04 | 37 | 2 |  |  | A pane status message (feedback for :agents list, :mcp pin, ...) must stay visible on the OIA row of the non-Legacy profiles even when the detail segments would push it off the edge. |
| tests/support/phase60.rs | A01 | 148 | 0 |  |  | Shared raw-socket helpers for the Phase 60 web-surface tests (HTTP + RFC 6455 client). A minimal masked-frame WebSocket client. |
| tests/swarm_wiring.rs | A10 | 113 | 2 |  |  | Swarm wiring: colon parse -> Action -> WindowManager::apply and RPC share one implementation. |
| tests/tab_completion_and_streaming.rs | A04 | 306 | 5 |  |  | (no header) tests e.g. tab_completes_unique_filesystem_path_and_colon_commands,tab_and_shift_tab_cycle_multiple_candidates_and_render_completion_bar,streaming_foreground_command_keeps_floating_prompt_ |
| tests/tab_cycle_focus.rs | A05 | 228 | 9 |  |  | Ctrl+Tab / Ctrl+Shift+Tab move between the windows of the session (deck order), and Ctrl+Alt+Tab / Ctrl+Alt+Shift+Tab (:focus all [prev]) walk every pane and every open side |
| tests/tektronix_and_graphical_canvas.rs | A02 | 266 | 5 |  |  | (no header) tests e.g. tektronix_4010_4014_decodes_10bit_12bit_vectors_point_incremental_styles_and_phosphor_decay,modern_retained_canvas_scene_sprites_physics_aabb_collision_plots_and_image_inspector |
| tests/terminal_torture_and_stress.rs | A02 | 628 | 6 |  |  | (no header) tests e.g. split_top_and_split_bottom_modes_partition_command_and_output_panes_with_zero_overlap,selectable_outline_styles_and_themeable_dos_drop_shadows_render_accurately,full_control_seq |
| tests/theme_import_coverage.rs | A07 | 361 | 17 |  |  | Coverage for ui::theme_import: format detection, per-format parsing, export round-trip, file loading. |
| tests/tmux_link_live.rs | A12 | 191 | 1 |  | cfg(unix) | Live integration test of the persistent tmux link against a REAL tmux server. |
| tests/tmux_link_transcripts.rs | A12 | 330 | 12 |  |  | Recorded tmux -CC control-mode transcripts fed through the real splitter, bridge and pumps into a headless pane, with assertions on the resulting screen and on every command Bilterm |
| tests/tron_lightcycle.rs | A07 | 259 | 9 |  |  | TRON light cycles: the animated border of the active window (:cycles, [appearance] lightcycle_speed). The phase is fixed with WindowManager::set_lightcycle_phase, so every assertion is deterministic. |
| tests/tron_look.rs | A07 | 222 | 7 |  |  | TRON look: --tron, :tron on/off/toggle, :style tron, the F11 cycle, the TRON palette on a rendered frame, contrast, and the config save/load round trip. |
| tests/v020_features.rs | A14 | 108 | 1 |  |  | (no header) tests e.g. v020_end_to_end_canvas_search_vi_copy_url_yank_and_exit_telemetry |
| tests/v030_features.rs | A14 | 225 | 4 |  |  | (no header) tests e.g. v030_osc9_progress_gauge_and_decset_2031_color_scheme_notifications,v030_quickselect_3270_field_hints_detects_urls_paths_ips_and_shas,v030_inspector_modal_top_menubar_read_only_ |
| tests/v040_v050_gpu_ghostty_tmux_graphics.rs | A02 | 131 | 3 |  |  | (no header) tests e.g. ghostty_c_abi_vtable_terminal_processes_bytes_resizes_and_replies,kitty_graphics_and_sixel_decode_and_render_on_tui_and_gpu_surfaces,tmux_control_bridge_hydrates_layout_panes_an |
| tests/v060_v070_v100_release_features.rs | A14 | 137 | 2 |  |  | (no header) tests e.g. v060_command_palette_custom_keybindings_and_crt_scanlines_work,v070_osc9_osc777_notifications_triggers_and_asciicast_v2_recorder_work |
| tests/v110_v120_v130_automation_api_mcp_playbooks.rs | A09 | 321 | 4(1) |  |  | (no header) tests e.g. v110_jsonrpc_control_plane_manages_workspace_panes_and_safety_guards,v120_mcp_server_protocol_exposes_and_executes_agent_tools,v130_declarative_playbook_and_live_tcp_rpc_client_ |
| tests/v2_phases_30_to_34_integration.rs | A14 | 374 | 3 |  |  | Milestone v2.0 (Phases 30–34) End-to-End Integration & Verification Suite. |
| tests/video_canvas_tui_and_ffmpeg.rs | A13 | 144 | 8 |  |  | Video canvas TUI half-block rendering, OSD bar, real ffmpeg-pipe frame reading and backend/surface diagnostic status messages (VID-01..02, TEST-R01). |
| tests/voice_and_oia_surface_badge.rs | A07 | 211 | 13 |  |  | OIA surface-mode badge ([TUI] / [GUI]) and :voice pre-flight diagnostics. |
| tests/vt_fuzz_property.rs | A02 | 366 | 8 |  |  | Property-style fuzzing of the VT parser + screen with a hand-rolled deterministic PRNG (fixed seeds, no extra dependencies; identical streams on every OS / architecture). |
| tests/vt_split_invariance.rs | A02 | 356 | 15 |  |  | The control-sequence scanner is stateful: however PTY output is chunked, the terminal ends up in the same state and emits the same events as when the bytes arrive in one piece. |
| tests/vt_worker_and_snapshot_seam.rs | A02 | 365 | 8 |  |  | (no header) tests e.g. grid_snapshot_captures_extended_sgr_underlines_overline_and_underline_rgb,horizontal_resize_reflows_soft_wrapped_lines_and_emits_in_band_2048_report,dedicated_vt_worker_thread_p |
| tests/vte_f10_quake_hint.rs | A03 | 31 | 3 |  |  | VTE host terminals (GNOME Terminal, Tilix, ...) swallow F10 as their menu accelerator, so the default F10 -> Quake binding silently does nothing. vte_f10_hint explains this at startup. |
| tests/vttest_esctest_fuzz_torture.rs | A02 | 107 | 2 |  |  | (no header) tests e.g. vttest_esctest_split_byte_boundaries_and_parameter_bombs_never_panic_or_corrupt_buffer,sixteen_simultaneous_sessions_tile_stack_overlap_shuffle_and_zoom |
| tests/wm_toggle_key_repeat.rs | A05 | 85 | 3 |  |  | KeyEventKind::Repeat handling: auto-repeat of a chord the WM consumes as a toggle is dropped, while auto-repeat of keys forwarded to the pane (raw/alt-screen passthrough) is preserved. |
| tests/xterm_modifier_encoding.rs | A03 | 137 | 6 |  |  | xterm modifier encoding for cursor, editing, and function keys sent to the PTY (CSI 1;m X / CSI n;m ~, m = 1 + Shift + 2*Alt + 4*Ctrl), plus byte-identical unmodified encodings. |
