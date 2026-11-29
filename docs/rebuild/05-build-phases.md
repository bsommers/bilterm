# 05 - Phased Build Order, Work Packages and Risks

Conventions: "WP" = work package, sized for one agent working in its own worktree on one branch/PR (S = under 1 day of agent work and < 500 changed lines, M = 500-1500 lines, L = 1500-3000 lines; L must be split unless indivisible). Feature IDs refer to `01-product-inventory.md`; quirk IDs (Q-nnn) to `02-quirks-and-fixes.md`; tests to `04-test-strategy.md`. "Port tests" means: re-create the listed original test files (by name in `04` appendix) against the new APIs so that every original assertion still holds, unless the assertion encodes a quirk marked FIX, in which case the test is rewritten to assert the clean behaviour and the change is recorded in the PR.

## 0. Ground rules for sequencing

1. Build bottom-up along the crate dependency direction (`03-architecture.md` section 3), but keep an end-to-end vertical slice alive from Phase 2 onward: a headless workspace you can drive with `Action`s and read back as a rendered text frame.
2. The registry (`CommandSpec`) and `Action` enum are the integration contract. They are created in Phase 1 with the full variant list from `01` ACT- items (stub handlers return `ActionError::NotYetImplemented`), so later phases only fill handlers and never re-open the enum. The coordinator owns the enum and registry files (merge-conflict hotspots).
3. Every PR must keep `scripts/verify.sh` green. Unimplemented-feature tests are present but gated with `#[ignore = "phase N: FEATURE-ID"]`; the `skips.txt` report must list zero ignores at the end of Phase 10 (hard release gate).
4. Parallelism: WPs in the same phase that own disjoint crates/directories run in parallel. Verification is still serialised (one `verify.sh` at a time, see `06`).
5. The original 3.5.0 repository is the oracle. Keep it checked out read-only (a detached worktree of `origin/main` at tag `v3.5.0` or later) and use it for differential tests (section 11).

## Phase 0 - Foundations (1 coordinator, 2-3 parallel WPs)

Goal: empty but fully gated workspace.

| WP | Content | Size | Depends |
|---|---|---|---|
| P0-1 | Cargo workspace, crate skeletons per `03` section 3, `rust-toolchain.toml` (1.90, MSRV 1.88), `rustfmt.toml`, `deny.toml` (same allow-list), `flake.nix` (version read from Cargo.toml), `.gitignore`, licence Apache-2.0, `clippy.toml` | S | - |
| P0-2 | `scripts/verify.sh` + `verify.ps1` reimplementing the original contract: single-line result, `target/verify/<stage>/{status,fail.txt,log}`, `summary.tsv`, `report.md`, `junit.xml`, `skips.txt`, flags `--quick --failed --integration --shard K/N --tier --only --match --coverage --xvfb --fmt --list --groups --status`; isolated short `TMPDIR` (`/tmp/btv.XXXXXX`, because macOS socket path limit 104) and private `XDG_*`/`HOME`; one stage per `tests/*.rs` plus `clippy`, `unit`, `arch`; exit codes 0/1/2 | M | P0-1 |
| P0-3 | `scripts/worktree.sh` (new/relocate-target/where, roots from env or git config), `scripts/ci-local.sh` (build --locked, verify, classic goldens, cargo deny), `scripts/coverage.sh`, `scripts/semgrep-gate.py` + `.semgrep/` rules (port), `scripts/sec-tool.sh` | S | P0-1 |
| P0-4 | `bilterm-fs`: `secure_fs` complete (all rules in `03` section 9.1) + `paths` + `limits` module; port tests `phase19_security_cli.rs` secure_fs parts and inline `secure_fs` tests | M | P0-1 |
| P0-5 | `bilterm-testkit`: fake clock, tempdir env isolation helper (`ENV_LOCK` replacement via per-test env struct, not process-global mutation), seeded RNG, mock PTY, text-frame renderer, insta wrappers, live-driver support port | M | P0-1 |
| P0-6 | Arch gate scaffolding `tests/arch_*.rs` (R01-R10) with thresholds; most start as `warn` and flip to `deny` as code lands | S | P0-1 |

Definition of done (DoD): `scripts/verify.sh` prints `PASS`, on Linux, macOS (arm64) and Windows x64 (`verify.ps1`); `cargo deny check` passes; worktree script works; docs `docs/architecture/adr/0001-workspace.md` records the crate split.

## Phase 1 - Core vocabulary (parallel: 3 WPs)

| WP | Content | Size | Depends |
|---|---|---|---|
| P1-1 | `Action` enum with all 183 variants + sub-operation enums (ACT-001..183), serde, `Origin`, `Capability`, `ActionError`, `Outcome` | M | P0 |
| P1-2 | `CommandSpec` registry skeleton + generators: colon grammar parser, completer, help text, man page, shell completions, RPC describe table; `surface_parity` test with waiver list | L (split: registry macro / generators / parity test) | P1-1 |
| P1-3 | Geometry, split tree, z-stack, layout profiles (built-ins default, single, dual-v, dual-h, main-side, quad, cascade), pure functions; port `layout_profile_coverage.rs`, `layout_profiles_and_autosave.rs` (logic parts), `phase3_window_manager.rs` geometry assertions | M | P0 |
| P1-4 | Config model: sectioned structs, legacy-alias table, `ConfigKey` registry (CFG-001..), validation, `toml_edit` save preserving comments, dotted get/set; port `config_*` tests, `api_config_commands.rs` | L (split by section) | P0 |

DoD: all ACT/CFG/CMD-registry unit tests green; `bilterm ctl describe`-equivalent prints the registry; generated `docs/API.md` and man page diff-test passes.

## Phase 2 - VT, PTY, composite pane, headless workspace (parallel: 4 WPs)

| WP | Content | Size | Depends |
|---|---|---|---|
| P2-1 | `bilterm-vt`: `TerminalBackend`, vt100-ctt backend, mock backend, scrollback (caps), scanners (OSC 7/52/133, title), graphics (sixel/kitty/iTerm) and Tektronix with bounds; VT conformance table in `01` (VT-); port `hardening_vt_untrusted_output.rs`, `malformed_input_robustness.rs`, `vttest_esctest_fuzz_torture.rs`, `font_scaling_and_dec_line_attrs.rs`, inline vt tests (68) | L (split: engine+scrollback / scanners+graphics) | P0 |
| P2-2 | `bilterm-pty`: `PtyHost`, portable-pty impl, reader (unix poll + self-pipe, Windows thread), writer queue, wake notifier, child watch, shell integration (zsh/bash/fish/pwsh), handover/fd-pass (unix); port `guard02_pane_transport.rs`, `echo_latency.rs`, `p4_c1_supervisor.rs` PTY parts | L (split) | P0 |
| P2-3 | `CompositePane`: prompt editor, history store (state dir, 0600), scroll/copy/search, completion (nucleo), line discipline, typography; PANE- items; port `phase2_prompt_ergonomics.rs`, `pane_typography_coverage.rs`, `copy_*`, `composite_pane_snapshots.rs`, inline pane tests (97) | L (split) | P2-1, P2-2 |
| P2-4 | `Workspace` façade skeleton with `new_headless(cols, rows)`, `CompositePane::new_headless`, text-frame snapshot renderer in testkit | S | P1, P2-3 |

DoD: a test can create a headless workspace, apply `Action::SplitH`, feed bytes to a mock PTY, and assert the screen via snapshot; echo-latency and perf budgets (see `04`) meet the numbers on Linux.

## Phase 3 - Workspace model: windows, sessions, drawer, focus (parallel by sub-model)

| WP | Content | Size |
|---|---|---|
| P3-1 | `Windows` + `Focus` + modal stack + key modes (WM- items, FOCUS-01); port `phase3_window_manager.rs`, `guard03_focus_isolation.rs`, `focus_hold_detach_vt_fixes.rs` | L |
| P3-2 | `Sessions`: persistence (`SESSION_FORMAT_VERSION` 1, older read as 0, newer refused), session order file, layout profile meta, journal (`JOURNAL_SCHEMA_VERSION` 1), restore incl. cwd per pane; fix Q on Windows restore test; port `layout_profiles_and_autosave.rs`, `session_*` tests | L |
| P3-3 | `Drawer`/navigator: stable order, drag + keyboard reorder, hover, preview, two-line rows, move window between sessions, keep-last default; port `drawer_*`, `navigator_two_line_rows.rs`, `panel_*` | L |
| P3-4 | `Clip` (clipboard registry, OSC 52, text paste, bracketed paste, unicode); `Bus` (context bus, traffic meter); `Agents` (panes, watchdog, mail envelope, fleet, HUD); port `clipboard_*`, `pane_mail_envelope.rs`, `agent_echo_lock_parity.rs`, `agents_launch_affordances.rs` | L |
| P3-5 | Unified find registry and session find (`:find`, Ctrl+X &) | M |

DoD: every `Action` that targets the model has a working handler and a headless test; `ARCH-R02` flips to deny and passes.

## Phase 4 - Render, input, app loop (MVP: usable local TUI)

| WP | Content | Size |
|---|---|---|
| P4-1 | `bilterm-render`: workspace widget, chrome (3270 + Turbo Vision styling), themes (Obsidian default, CGA/VGA, `.itermcolors`, high-contrast), menubar, status bars, help overlay, glyph sanitisation; goldens via `check_classic_goldens.sh` | L (split) |
| P4-2 | `bilterm-input`: key decode, key profiles/modes, leader chords, Linux F-key routing, kitty keyboard protocol, mouse (MOUSE- items), modal guards; port `input_*coverage*.rs`, `linux_fkeys_and_key_routing.rs`, `menubar_mouse_and_leader_m.rs` | L (split) |
| P4-3 | `bilterm` bin: App loop per `03` section 4 (biased select, frame pacer, restore guard, signals), logging; port `app_loop_wake.rs`, `perf_render_frame.rs` | M |
| P4-4 | Inspector (F9, `:inspector`), `-g` PPM render, media gfx flush; port inspector tests | M |
| P4-5 | Menubar and help generation from registry; keymap defaults generated from registry | M |

DoD (milestone M1 "dogfood"): on Linux the owner can launch `bilterm`, split, float prompt, run vim/htop (alt-screen hides prompt), use drawer, save/restore a session. The PR lists which of Linux/macOS/Windows were run.

## Phase 5 - Control surfaces (parallel by surface; all generated from registry)

| WP | Content | Size |
|---|---|---|
| P5-1 | Colon commands: all CMD- items lowering to Actions (executors per domain in `apply/`); port `colon_*`, `phase*` command tests | L (split by domain, 4-5 WPs) |
| P5-2 | CLI via clap: all CLI- items, `ctl` dynamic, completions, man; port `config_keys_and_cli_args.rs`, `multi_daemon_cli.rs` | M |
| P5-3 | RPC server (unix/TCP), auth, policy gating (`Gate`/`Capability`), instance registry, all RPC- methods; port `api_*` tests | L (split by domain) |
| P5-4 | HTTP + SSE + WS + web view model + web UI static serving; port `api_http.rs`, `api_server_edges.rs` | M |
| P5-5 | MCP stdio server and all MCP- tools/resources; port `api_mcp_resources.rs`, `mcp_*` | M |
| P5-6 | Playbooks (`run`, `-p`), `agent-guide` embedding and `agents-md` | S |

DoD: `surface_parity` has an empty waiver list except documented waivers; `api_conformance` equivalent passes; golden docs regeneration yields no diff.

## Phase 6 - Daemon, attach, supervisor, tmux, remote (parallel)

| WP | Content | Size |
|---|---|---|
| P6-1 | Daemons: registry JSON, singleton lock, restart, supervisor (`.sup`, `.stop`), limits (RSS, Windows job objects), heartbeat; port `daemon_*` (10 files), `p4_c1/c2/c4` | L |
| P6-2 | Attach protocol v1 (magic `BTHS`, 12-byte header, 23 message types), listener, client TUI, `--ro`, detach chord Ctrl-] d, `attach.kick`, origin refusal; port `attach_a2.rs`, `attach_a7.rs`, `attach_kick.rs`, `live_daemon_detach_attach.rs`, `scripts/attach_smoke.py` | L |
| P6-3 | Live session transfer and takeover (`xfer`, `takeover` sockets, unix only), host state persistence | M |
| P6-4 | tmux -CC bridge and link state machine; port `tmux_*` tests | L |
| P6-5 | Remote/SSH profiles and fleet exec | M |

DoD: M2 "daemon parity": multi-daemon, detach/attach, restart-live with no state loss on Linux and macOS; Windows runs the TCP path and passes `windows-smoke-test.ps1`.

## Phase 7 - Editor, agents extras, clipboard images, swarm, traffic

| WP | Content | Size |
|---|---|---|
| P7-1 | Editor window (modal, menus, markdown, confinement, artifact hardening, API editor verbs); port `editor_*` | L |
| P7-2 | Clipboard image paste: detect/source/store, `ImageStore` (two-tier LRU, dedupe by content hash, pinning), path-paste default, passthrough option, shell-out sources, budgets 10/32/256 MiB, startup orphan sweep, `[clipboard.images]` tunables; port `clipboard_image_paste.rs`, `clipboard_command_grammar.rs` | L |
| P7-3 | Swarm (DAG/heal/review/worktree), traffic monitor UI, MCP root console (renamed, see Q-135 default) | M |
| P7-4 | Studio preview server (ONLY if owner approves, see D-04): loopback, CSP, per-connection workers, token redaction, CSPRNG reuse, `expected_revision` saves | L |

## Phase 8 - Media and voice (features)

| WP | Content | Size |
|---|---|---|
| P8-1 | Browser canvas pane (CDP, synthetic mode, file-URL gate), video canvas (ffmpeg) | L |
| P8-2 | Retro TTS (formant synth, voices, `bilterm say`, players per OS, WAV output), STT workers/providers | L |
| P8-3 | DOS mode (feature `dos`): manifest + sha256, download, fatfs image (byte-reproducible), QEMU backend, `dos setup|remove|doctor`; port the 151 inline dos tests and `dos_surface_parity.rs`; fix Q (19 Windows failures) | L (split) |
| P8-4 | tmux/ghostty optional backends decision (ghostty stays optional/unsupported) | S |

## Phase 9 - GUI hosts and platform hardening

| WP | Content | Size |
|---|---|---|
| P9-1 | `GuiHost` trait + software rasteriser + font loading + X11 host | L |
| P9-2 | Win32 GDI host; macOS AppKit host | L each |
| P9-3 | Windows: ConPTY specifics, job objects, TCP IPC, BCryptGenRandom, PowerShell image path, ACL hardening decision; run on x64 and ARM64 VMs | L |
| P9-4 | macOS: both arches, ad-hoc codesign, short TMPDIR path handling | M |
| P9-5 | BSD best-effort smoke (no VM yet: report as UNVERIFIED unless one is provisioned) | S |

## Phase 10 - Release, docs, migration, parity audit

| WP | Content | Size |
|---|---|---|
| P10-1 | Release scripts (`build-release-assets.sh`, `build-release-mac-win.sh`, `build-windows-vm.sh`, `build-binaries.sh`) with `--dos` switch; installers `install.sh`/`install.ps1`/`setup.*`; asset naming per `07` | M |
| P10-2 | Docs: user guide, README, how-to, API.md (generated), man page (generated), `bilterm agents-md`, ADRs | M |
| P10-3 | Migration tooling: config alias reader, session file reader for format 0 and 1, `bilterm doctor migrate` | M |
| P10-4 | Parity audit: walk every ID in `01`, link each to a passing test, zero ignores, differential run against 3.5.0 (section 11) | M |
| P10-5 | Performance/stress/torture tiers and coverage floor | M |

DoD: all releases targets built and smoke-tested (`windows-smoke-test.ps1` on x64 and ARM64, install scripts verified), `SHA256SUMS` merged, `gh release view` lists every asset, zero ignored tests, parity matrix complete.

## 11. Differential testing against 3.5.0

- Wire/golden parity: record RPC request/response transcripts, attach handshake bytes, session TOML files and rendered frames from the original (headless, fixed size, fixed seed) and replay them against the rebuild. Differences must be either listed in `02` as FIX or fail the test. Store transcripts under `tests/fixtures/compat/` with the original commit hash in a README.
- The original source's test files are the primary oracle; the mapping table in `04` appendix gives the target test name for each.

## 12. Milestones summary

| Milestone | After phase | Observable |
|---|---|---|
| M0 gated skeleton | 0 | verify PASS on 3 OS |
| M1 local TUI dogfood | 4 | owner can use it daily locally |
| M2 control plane | 5 | `ctl`, MCP, HTTP all work, parity test green |
| M3 daemon parity | 6 | detach/attach/restart-live |
| M4 feature parity | 8 | all 01 items implemented |
| M5 release candidate | 10 | assets, docs, migration, zero ignores |

## 13. Risk register

| ID | Risk | Likelihood | Impact | Mitigation |
|---|---|---|---|---|
| R-01 | Scope: 3,600 tests, 4,000+ lines of inventory; agent loses track | high | high | stable IDs, parity matrix (P10-4) tracked from Phase 1 in `docs/rebuild/PROGRESS.md`; each PR lists IDs |
| R-02 | `CommandSpec` macro design too clever, slows compile or blocks parallel work | med | high | spike in P1-2 with 10 commands before generating all; fall back to a plain `static` table |
| R-03 | Flaky tests (see `04` flaky catalogue: shared env vars, sleeps, socket path length, parallel verifies) | high | med | testkit isolation, polling-with-deadline helpers, short TMPDIR, no process-global env mutation, quarantine policy: a flaky test is fixed within one PR, never retried silently |
| R-04 | Windows and macOS regressions discovered late | med | high | run `verify` on macOS and Windows from Phase 0 and at the end of every phase; per-phase DoD lists platforms |
| R-05 | Windows ARM64 / Parallels build host unavailable | med | med | mark UNVERIFIED in PR, do not block; owner restarts host; keep x64 run mandatory |
| R-06 | Behavioural drift from "quirk fixes" breaks users | med | med | `07` alias/deprecation rules; owner decisions D-xx resolved before the affected WP starts |
| R-07 | vt100-ctt limitations (no scrollback hooks, features) | low | med | `TerminalBackend` trait keeps swap cost low; ghostty remains optional |
| R-08 | Disk exhaustion / I/O stalls from parallel builds | high | med | one verify at a time, `CARGO_BUILD_JOBS=4`, targets outside `/tmp`, cleanup rule |
| R-09 | Security regressions (gating forgotten on a new action) | med | high | `Capability` mandatory in `CommandSpec` (compile error if missing), `Gate` tests per capability, semgrep gate |
| R-10 | GUI hosts (Win32/AppKit/X11) are hard to test headless | high | low | software rasteriser golden tests; GUI hosts last (Phase 9) and optional for M4 |
| R-11 | Unmerged work (Artifact Studio PR #180, PRs #196/#197) changes inventory mid-build | med | med | inventory marks STATUS; do not build Studio without D-04; re-diff `origin/main` at start of each phase |
| R-12 | Optional crates (libghostty-vt needs Zig and network at build) break builds | low | low | never in default features; not CI-gated |
| R-13 | Differential fixtures from original leak personal paths | low | med | scrub fixtures; fixed fake HOME in recording |

## 14. Progress tracking

Maintain `docs/rebuild/PROGRESS.md` in the rebuilt repo: one row per feature ID with state (`todo | in-progress | done | waived`), PR number, test names, platforms verified. The Phase 10 parity audit is a mechanical check that no row is `todo`.
