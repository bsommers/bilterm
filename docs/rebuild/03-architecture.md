# 03 - Target Architecture

This document defines how the rebuilt Bilterm is structured. It is prescriptive. Where it deviates from the as-built system (3.5.0, 182,206 lines in `src/`, 119-file `wm`, 80-file `ui`), the reason is a quirk or accidental-complexity item in `02-quirks-and-fixes.md`. Feature behaviour is defined in `01-product-inventory.md`; this document defines where it lives.

## 1. Design goals (ranked)

1. Behavioural parity with 3.5.0 for every item in `01-product-inventory.md` marked KEEP, minus fixed quirks.
2. One definition per capability: every user-triggerable operation is declared once and projected onto all surfaces (key, mouse, colon, CLI, RPC, MCP, menu, help, completions, man page).
3. Deterministic and headless-testable: the whole workspace can run with no terminal, no real PTY, no clock, no network.
4. Small modules, narrow public APIs, private fields. A reviewer can hold one module in their head.
5. Security by construction: untrusted input is parsed by bounded decoders; filesystem access only through `secure_fs`; write-capable remote operations are gated.
6. Portable: Linux, macOS (arm64 + Intel), Windows (x64 + ARM64) are first-class; BSD best-effort. Platform differences sit behind traits, not scattered `#[cfg]`.

## 2. As-built problems the architecture must remove

| Problem (evidence) | Rebuild answer |
|---|---|
| `WindowManager` god object: 60+ fields, `impl` spread over 119 files (`wm/mod.rs:200`) | Split into cohesive sub-models behind a thin façade (section 5) |
| ARCH-R02 (private fields) aspirational: ~2,517 `pub` and 84 `pub(crate)` fields, no test | Enforce with a real gate test (section 10) |
| Four hand-synchronised surfaces: colon parse/execute pairs (52 files), `RPC_METHODS` (~175), MCP tools (34), CLI subcommands, plus hand-written help, completions, man page | Single `CommandSpec` registry generates all (section 6) |
| Three to four state-dir resolvers (`launcher.rs`, `wm/session.rs`, `pane/history_store.rs`, `api/rpc.rs`) | One `paths` module (section 8) |
| Platform seams are inline `#[cfg]` in 80 files | `platform` crate/module with traits (section 7) |
| Three native GUI loops duplicating the event pump | One `GuiHost` trait, one shared pump (section 7) |
| Hand-rolled argv dispatcher `main.rs` (856 lines) with ordered if-chain | `clap` derive with generated completions/man (section 6) |
| Version in 4 places (Cargo.toml, man header, flake.nix, daemon registry uses CARGO_PKG_VERSION) | Single source: Cargo.toml; others generated/tested |
| Large optional subsystems (`dos`, `swarm`, `stt`, `speech`, `mcp_console`) in the core crate | Separate workspace crates behind features (section 3) |
| `Result<_, String>` across API layer | Typed errors with stable codes (section 11) |

## 3. Workspace and crate layout

A Cargo workspace, edition 2024, MSRV 1.88, pinned toolchain 1.90 (`rust-toolchain.toml`, components rustfmt+clippy). Crates communicate only through the public APIs listed; dependency direction is strictly downward in this list (a crate may depend on those above it).

| Crate | Responsibility | Key public API | Target size |
|---|---|---|---|
| `bilterm-core` | Pure data and logic with no I/O: `Action`, `Command`, ids, geometry, split tree, z-stack, layout profiles, config model + validation, error codes | `Action`, `CommandSpec`, `Geometry`, `Config` | <= 8k lines |
| `bilterm-fs` | `secure_fs`, `paths` (state/config/runtime/log dir resolution), atomic/durable writes | `SecureDir`, `private_runtime_dir`, `Paths` | <= 2k |
| `bilterm-vt` | `TerminalBackend` trait, vt100-ctt backend, mock backend, scrollback, scanners (OSC 7/52/133, title, sixel/kitty/iTerm graphics, Tektronix), optional ghostty backend | `TerminalBackend`, `Screen`, `ScanEvent` | <= 9k |
| `bilterm-pty` | `PtyHost` trait, portable-pty impl, reader/writer threads, wake notifier, handover/fd-pass (unix), supervisor/limits, ConPTY specifics | `PtyHost`, `PtySession`, `PtyEvent` | <= 4k |
| `bilterm-model` | Workspace model: `Workspace`, `Session`, `Window`, `Pane` (composite pane: prompt + canvas), focus, drawer model, agents, context bus, clipboard registry, traffic meter; `Workspace::apply(Action)` | `Workspace`, `apply`, `Event` | <= 15k |
| `bilterm-render` | ratatui widgets, themes/design tokens, menubar, drawer widgets, chrome, glyph sanitisation, media gfx flush; `WorkspaceFrameRenderer` trait | `render(&Workspace, Frame)` | <= 14k |
| `bilterm-input` | Key/mouse decode to `Action`, keymaps/profiles, modal guards, leader chords | `KeyMap`, `decode(Event) -> Vec<Action>` | <= 7k |
| `bilterm-api` | RPC server (unix/TCP), HTTP+SSE+WS, MCP stdio server, playbooks, instance registry, auth, method dispatch generated from registry | `ApiServer`, `RpcHandler` | <= 8k |
| `bilterm-attach` | Attach wire protocol (magic `BTHS`, v1), host listener, client TUI, kick | `AttachHost`, `AttachClient` | <= 5k |
| `bilterm-daemon` | Named daemons, registry, singleton lock, restart, live transfer/takeover, supervisor | `DaemonManager` | <= 4k |
| `bilterm-editor` | Modal editor window, confinement, artifact hardening; (Studio preview server when approved) | `EditorWindow` | <= 3.5k |
| `bilterm-media` (feature) | Browser canvas (CDP), video canvas (ffmpeg), clipboard images | | <= 7k |
| `bilterm-voice` (feature) | Retro TTS (formant), STT workers | | <= 5k |
| `bilterm-dos` (feature `dos`) | FreeDOS mode: manifest, download, fatfs image, QEMU backend | | <= 9k |
| `bilterm-tmux` | tmux -CC control-mode bridge and link state machine | | <= 3k |
| `bilterm-gui` (feature `gui`) | Native GUI hosts per OS behind `GuiHost` | | <= 6k |
| `bilterm` (bin) | argv (clap), mode selection, App loop wiring, terminal restore guard, logging | `main` | <= 2k |
| `bilterm-testkit` (dev only) | Headless harness, fake clock, mock PTY, fixtures, golden helpers | | <= 3k |

Rationale: compile-time isolation (changing a widget does not rebuild the PTY layer), enforced dependency direction (the model cannot import ratatui), and optional subsystems cost nothing when not built. If the builder judges a crate split premature in Phase 0, keep modules in one crate but preserve the same module boundaries and the dependency-direction rule via a test that parses `use` paths (section 10). Total budget is similar to today but with no file over ~1000 lines.

Feature flags: `ghostty-vt` (optional, unsupported, not CI-gated; needs Rust 1.90 + Zig 0.15.2), `gui`, `dos`, `voice`, `media`. Default = TUI + daemon + API + attach + editor + tmux + clipboard text. Resolve Q on the empty `gui` flag: the new `gui` feature really gates the GUI crate.

## 4. Process and threading model

Keep the proven model; formalise it.

- Single owner of mutable workspace state: the **loop task**. No `Arc<Mutex<Workspace>>`. All mutation happens in `Workspace::apply(Action)` or in `Workspace::pump(Inputs)` on that task.
- Runtime: tokio multi-thread, `block_on(real_main())`. Blocking work (PTY reads/writes, child waits, ffmpeg, CDP, STT) lives on dedicated OS threads or `spawn_blocking`; they communicate by bounded `mpsc` channels and atomics only.
- PTY: one reader thread and one writer thread per pane. Reader pushes `PtyEvent::{Output(Vec<u8>), Exited(Option<u32>)}` into a channel (capacity 32) and calls `wake::notify_output()`. Writer owns a bounded queue (8 MiB cap) so UI never blocks on a full PTY.
- Event loop `select!` is biased in this order (preserve; document in code): tick (16 ms) -> shutdown signals -> host terminal events -> RPC requests -> frame deadline -> PTY output wake. PTY drain is bounded (32 chunks x 8 KiB per pane per turn) then `yield_now`.
- Frame pacing: `FRAME_FLOOR` 8 ms (<=125 fps); `ECHO_GRACE` 2 ms after input that wrote to a PTY so echo lands in the same frame.
- Foreground TUI serves RPC by lending the live `Workspace` to the `RpcHandler` on the loop task (request channel), so `bilterm ctl` acts on exactly what the user sees. Daemons own a headless or host-PTY `Workspace` with the same code path. There is no second implementation of any command for the API.
- Session-host daemon (`--host-ptys`) ticks PTYs every 25 ms and persists host state at most once per 500 ms.
- Supervisor is a tiny single-thread process dispatched before the tokio runtime exists.
- Terminal restore guard restores raw mode, mouse capture, bracketed paste, alt screen and kitty keyboard flags on drop, error return, signal and panic hook.
- Time is injected (`Clock` trait) everywhere a test would otherwise sleep. Randomness for tokens uses OS CSPRNG through one `secure_rand` function (fix: today /dev/urandom on unix, BCryptGenRandom on Windows in different places).

## 5. Workspace model decomposition

`Workspace` (façade) owns these sub-models, each in its own module with private fields and a narrow API; cross-model operations are methods on the façade only:

| Sub-model | Owns | Replaces (as-built) |
|---|---|---|
| `Layout` | split tree, z-stack, geometry, profiles (default, single, dual-v, dual-h, main-side, quad, cascade), autosave | wm/layout_*, split code |
| `Windows` | window records, titles/rename lock, placement, move between sessions | wm/window*, registry |
| `Sessions` | session list, order, persistence (`SavedWorkspaceSession`, `SESSION_FORMAT_VERSION`), restore, journal | wm/session*, journal |
| `Panes` | `CompositePane` instances (see below) by `PaneId`; the only removal path is `Workspace::remove_pane(id)` | wm panes |
| `Focus` | single keyboard owner, modal stack | FOCUS-01 |
| `Drawer` | navigator rows, stable order, drag/keyboard reorder, hover | wm/drawer + ui/drawer |
| `Agents` | agent panes, watchdog, mail envelope, fleet, HUD | wm/agents |
| `Bus` | context bus (`MAX_VALUE_BYTES`), traffic meter | traffic, context_bus |
| `Clip` | clipboard registry (text + images), OSC 52 outbound | clipboard_registry |
| `Link` | tmux link state, remote profiles | tmux/remote glue |
| `Gate` | origin flags (`local`, `api`, `attach`) and policy decisions | api_origin/attach_origin booleans scattered today |

`CompositePane`: PTY transport (`PtyHost`), `TerminalBackend`, prompt editor, history, scroll/copy/search, canvas scene, optional browser/video canvas. Fields private; submission only via `CompositePane::submit_command(&mut self)`. Panes never touch ratatui.

Origins: replace boolean flags (`api_origin`, `attach_origin`) with an explicit `Origin { Local, Api, Attach(ClientId) }` parameter passed to `apply`. Policy lives in `Gate::check(origin, &Action) -> Result<(), Denied>` using the action's declared `Capability` (section 6), so a new action cannot forget its gate.

## 6. Single-definition surfaces (uniform surfaces rule)

### 6.1 `Action`
`bilterm_core::Action` is the only command vocabulary. Every user-triggerable operation is an `Action`. It is `Clone + Debug + PartialEq + Eq`, plus `serde` (fix: today not serde, so RPC re-implements mapping). Execution: `Workspace::apply(origin, action) -> Result<Outcome, ActionError>` is the only mutator. Handlers are grouped by domain in `apply/<domain>.rs` (window, pane, session, editor, drawer, config, daemon, ...), each file <= ~800 lines.

### 6.2 `CommandSpec` registry (generated surfaces)
A declarative table in `bilterm-core` (build-time macro or `static` array) with one entry per capability:

```
CommandSpec {
  id: "window.move",              // stable dotted name = RPC method
  action: fn(&Args) -> Action,    // lowering
  colon: ["move", "mv"],          // colon names/aliases + arg grammar
  cli: Some("pane move"),         // optional CLI path
  rpc: true, mcp: Some(McpBinding),
  keys: default chords by context,
  menu: Some(MenuPath),
  capability: Capability::{Read, Mutate, ConfigWrite, ArtifactWrite, AgentMessaging, ClipboardImage, Daemon, Fs},
  args: [ArgSpec{name,type,default,doc}],
  doc: "one line"
}
```
Generated from it: colon parser/completer, RPC dispatch table and `rpc.describe`, MCP tool schemas, CLI subcommands (via clap builder), menubar entries, help overlay, shell completions (bash/zsh/fish), man page sections, default keymap, the Action-reachability table. A single test (`surface_parity`) asserts every `CommandSpec` is reachable on every surface it declares and every surface entry points to a spec (this generalises today's `action_reachability.rs`, `editor_surface_parity.rs`, `dos_surface_parity.rs`). A spec that omits a surface must say why (`surface_waiver: "reason"`), reviewed in PR.

### 6.3 CLI
`clap` derive for the static shape (`bilterm [OPTIONS] [COMMAND]`, subcommands `ctl, agent, pane, workspace, coords, find, daemon, supervisor, attach, ls|sessions, say, agents-md, dos, plot, run`, options `-c --config, -d --headless, --name, -l, --http, --host-ptys, --attach, --takeover, -G --gui, --tui, -m --mcp, -p, -g, -C, -M, --desktop-file, -S, -s, -t, -r, --cors-origin, --web-dir`), with dynamic `ctl <method>` from the registry. Unknown options never launch the GUI (fix for `leading_opts` workaround). Plain `bilterm attach [SESSION]` (layout re-attach) vs `bilterm attach <host|socket>` (remote attach) get distinct names: `attach` (remote/socket) and `session open <name>` (layout), keeping the old spelling as a deprecated alias with a notice (Q in 02).

### 6.4 RPC / HTTP / MCP
- JSON-RPC 2.0, newline-delimited, 1 MiB line cap, error codes via one `ErrorCode` enum (auth -32001 preserved, resource errors -32002/-32001 preserved for MCP).
- Transport adapters (`unix`, `tcp`, `http`, `ws`, `sse`, `mcp-stdio`) are thin; none contains domain logic.
- Method names are the `CommandSpec.id` values. Existing 175 names (see `01-product-inventory.md` RPC- items) are preserved; additions follow `domain.verb`.
- MCP tools: the 34 existing `bilterm_*` tool names are preserved as aliases generated from the registry; each multiplexed `action` argument maps to registry ids. `protocolVersion` "2024-11-05" retained; serverInfo name `bilterm-mcp`.

## 7. Platform abstraction seams

One `platform` module per crate that needs it, never inline `#[cfg]` in domain code. Traits (all with a pure-Rust fake in `bilterm-testkit`):

| Trait | Implementations | Replaces |
|---|---|---|
| `Ipc` (listener/connector, peer identity) | unix socket + SO_PEERCRED; Windows TCP loopback 127.0.0.1:7370 + token (named pipes later, owner decision) | api/server.rs, attach listener |
| `ProcessControl` (spawn, signal, liveness, job object/process group, RSS) | unix; Windows job objects | daemon/{process,liveness,rss,limits}.rs |
| `Clipboard` (text, image read via shell-out with bounded timeout: wl-paste, xclip, pngpaste, PowerShell) | per OS | clipboard*.rs |
| `GuiHost` (window, input pump, font raster) | Win32 GDI, macOS AppKit, X11 | three GUI loops |
| `Dirs` (config/state/runtime/data/log) | one implementation with XDG + `%LOCALAPPDATA%`/`%APPDATA%` handling | 4 resolvers |
| `Audio` (player) | aplay/afplay/winmm shell-outs | speech/player.rs |
| `TermRelaunch` (find a terminal emulator) | per OS | launcher_terminal.rs |

`unsafe` is confined to `bilterm-pty`, `bilterm-gui` and `platform` modules, each block with a `// SAFETY:` comment (lint-enforced: `clippy::undocumented_unsafe_blocks`). Current count is ~422 unsafe lines; target is lower, not zero.

## 8. Config, state and paths

- One `Paths` resolver (`bilterm-fs`): config file `-c` > `$XDG_CONFIG_HOME/bilterm/config.toml` > `~/.config/bilterm/config.toml` (all OSes for compat; on Windows additionally read `%APPDATA%\bilterm\config.toml` only if the former is absent, documented). State `$XDG_STATE_HOME/bilterm` > `~/.local/state/bilterm`; Windows logs `%LOCALAPPDATA%\bilterm\logs`. Runtime `private_runtime_dir`. Exact names and modes are fixed in `07-compat-migration.md`.
- Config model: sectioned TOML (`[appearance]`, `[keys]`, `[api]`, `[agents]`, `[clipboard]`, `[clipboard.images]`, `[daemon]`, `[editor]`, `[drawer]`, `[tts]`, `[stt]`, `[dos]`, ...) with serde defaults. As-built `BiltermConfig` is ~75 flat fields; the rebuild keeps every key readable under its legacy name via an alias table (see 07) but documents the sectioned names. `:set`/`config.set` use dotted keys resolved through a `ConfigKey` registry (type, default, validator, restart-required flag, API-writable = never). `:config save` preserves comments using `toml_edit`.
- Unknown keys: warn and preserve (fix for silent drop), never fail startup. Invalid value: report with key path and line, fall back to the default for that key only (as-built falls back to all defaults).
- `[api]` gating flags `allow_config_write`, `allow_artifact_write`, `allow_agent_messaging`, `allow_clipboard_image` default false and are never settable over the API.

## 9. Security architecture

1. `secure_fs` is the only way to create runtime/state/config directories and files: dirs 0700 created atomically and verified (real dir, not symlink, owned by euid, no group/other bits, never chmod'd); files 0600 `O_CREAT|O_EXCL|O_NOFOLLOW`; `write_private_file` = temp + fsync + rename; `write_private_file_durable` also keeps `.bak` and fsyncs the dir; `read_with_backup` falls back to `.bak` and renames corrupt primaries to `.corrupt`; `validate_safe_name` = `^[A-Za-z0-9_-]{1,64}$`; Windows degrades to plain creation plus an ACL step (new work: restrict to current user; owner decision on scope).
2. Enforcement is a gate, not a convention: a source-scan test fails on `std::fs::{write,create_dir_all,File::create,OpenOptions}` outside `bilterm-fs` and an allow-list (today only semgrep checks this).
3. Peer check: unix sockets 0600 in a 0700 runtime dir, SO_PEERCRED uid == euid on every connection; stale-socket probing never unlinks on PermissionDenied. Socket path limit 103 bytes: if the natural path exceeds it, fall back to a short per-user dir (fix: as-built hard error; issue #190 / PR #192 introduced short dirs and this must be part of `Dirs`).
4. TCP: bearer token file (>= 16 chars, 0600), first request must be `auth.login`, constant-time compare, non-loopback requires `--allow-remote`. HTTP loopback only, per-run 256-bit token at `<runtime>/bilterm-http.token`, Host/Origin checks (DNS rebinding), single optional `--cors-origin`, static serving confined to `--web-dir`, strict CSP for any preview server.
5. API write gating through `Gate` + `Capability` (section 5/6); denial text names the config key. File writes by automation confined (`Confined` policy: single file name, no traversal, no symlink); `Trusted` only for in-process playbooks and owner `ctl`.
6. Editor confinement (`confine_to_root`): canonicalise, plain-name tail, no symlink escapes, Windows `\\?\`/UNC/device names refused; plain UTF-8 regular files; 4 MiB max; overwrite needs `force=true`.
7. Bounded everything: RPC line 1 MiB, HTTP head 16 KiB/body 1 MiB, WS frame 1 MiB, web input 64 KiB, search results 500, MCP list page 100, API output ring 256 KiB (chunk 64 KiB, history 2,000), image 10 MiB/32 MiB mem/256 MiB disk, PTY writer queue 8 MiB. Every limit is a named constant in one `limits` module, documented, with a boundary test.
8. VT and image decoders treat input as hostile: caps on sequence length, image dimensions, palette/history growth; fuzz targets under `fuzz/` (cargo-fuzz) for the VT scanners, RPC line parser and image header parsers; the gate `hardening_vt_untrusted_output` equivalents stay.
9. Supply chain: `cargo deny check` (advisories, MIT/Apache-2.0/MPL-2.0/Unicode-3.0/Zlib allowed, wildcards denied, unknown registries denied), semgrep gate script, optional `cargo audit`.

## 10. Architecture gates (executable)

All gates are tests under `tests/arch_*.rs` run by `scripts/verify.sh` in the `unit` or `g:arch` group; none are documentation-only.

| Gate | Rule | Mechanism |
|---|---|---|
| ARCH-R01 | `input::decode` entry function <= 80 lines | source scan (keep: today `handle_wm_key_event`, file is 929 lines; the function is a thin dispatcher) |
| ARCH-R02 | no `pub` fields on `Workspace`, sub-models, `CompositePane` (struct-literal-only DTOs excluded by `#[dto]` marker) | `syn`-based scan; fails build (today: no test) |
| ARCH-R03 | no `vt100_ctt` type crosses `bilterm-vt` | grep of `use`/signatures |
| ARCH-R04 | `src/**/*.rs` soft target 800-1000 lines; hard backstop 1200 lines | test fails > 1200; warns > 1000 |
| ARCH-R05 | only `Workspace::apply` mutates workspace state from surfaces: every `Action` variant is reachable via at least one declared surface and every surface calls `apply` | surface_parity test |
| ARCH-R06 | `secure_fs` usage (section 9.2) | source scan |
| ARCH-R07 | dependency direction between crates/modules (core <- fs/vt/pty <- model <- render/input/api/attach/daemon <- bin) | `cargo metadata` + `use` scan |
| ARCH-R08 | no `unwrap`/`expect`/`panic!`/indexing-panics in non-test code of `api`, `attach`, `vt` scanners, `clipboard_image`, config parse | clippy lints `unwrap_used`, `expect_used` on those crates |
| ARCH-R09 | all numeric limits are named constants from `limits` | scan for repeated literals in decoders (heuristic, advisory) |
| ARCH-R10 | one version source: man page header, flake.nix and daemon registry version equal `Cargo.toml` | test |

(As-built documented 8 gates, B fragment lists them in `01`; rebuild keeps their intent and numbering R01-R04 and adds R05-R10.)

## 11. Error handling and logging

- Library crates: `thiserror` enums per crate (`FsError`, `PtyError`, `ApiError`, ...), with a stable `code()` string used by RPC (`error.data.code`) and CLI exit codes. No `Result<_, String>` in public APIs. Application boundary (`bilterm` bin): `color-eyre`.
- Policy denials are typed (`Denied { capability, config_key }`) and rendered consistently on all surfaces.
- Input errors from one event never end the loop; surfaced in the focused pane status line as `Input error: ...` (preserve), plus a `tracing::warn!`.
- Logging: `tracing` + env-filter via `RUST_LOG`, non-blocking appender to `<log_dir>/bilterm.log`. Fix: daemons and clients also initialise tracing (as-built they do not; daemon relies on stderr). Size-based rotation (keep 3 x 5 MiB) instead of a never-rotated file. `RUST_LOG=bilterm=debug` remains the documented incantation.
- Exit codes are a documented table (`0` ok, `2` usage, `5` protocol mismatch preserved for attach client, others in 07).

## 12. Rendering pipeline

PTY bytes -> `TerminalBackend::process` -> scanners -> pane state -> `needs_redraw`. Draw: `Workspace` resize -> `render_workspace(&Workspace, &mut Buffer)` (pure, no mutation; as-built mutates `resize_all` inside draw closure) -> glyph sanitisation (PUA) -> ratatui diff -> out-of-band media escapes (kitty/sixel/iTerm2/half-block) after the diff -> optional repaint request clears diff. `WorkspaceFrameRenderer` trait with `Ratatui` and `Gui` (software raster to RGBA/PPM/SVG, used by `-g` and by golden tests) implementations. Themes are data (`ThemeSpec`), including the Obsidian default, classic CGA/VGA palettes, `.itermcolors` import, and a high-contrast / colour-independent mode (owner is colourblind; no meaning by colour alone).

## 13. Dependencies (keep pinned majors)

ratatui 0.30, crossterm 0.29 (event-stream), portable-pty 0.9, vt100-ctt 0.17.1 (no default features), tokio 1.44 (full), futures 0.3, libc 0.2, color-eyre 0.6, thiserror 2, tracing 0.1 / tracing-subscriber 0.3 / tracing-appender 0.2, unicode-width 0.2, serde 1, toml 0.8, toml_edit 0.22, nucleo-matcher 0.3, serde_json 1, zune-jpeg 0.5 (std, x86, neon). Add: `clap` 4 (derive, completions via `clap_complete`, man via `clap_mangen`). Optional: libghostty-vt 0.2.2, sha2, fatfs 0.3.6 (no alloc, no chrono: byte-reproducible images), fscommon, flate2 (rust_backend). Dev: insta 1.42, tempfile 3.19, tokio test-util. Replace the custom `api::json::JsonValue` with `serde_json::Value` unless profiling shows a need (verify in Phase 2).

`[profile.dev] debug = "line-tables-only"` and `[profile.dev.package."*"] debug = false` are kept (cuts a full test build from ~19 GB to ~9 GB).

## 14. Directory layout of the rebuilt repository

```
Cargo.toml (workspace)  rust-toolchain.toml  deny.toml  flake.nix  rustfmt.toml
crates/<crate>/src/...  crates/<crate>/tests/...   (unit + crate-level integration)
tests/                   (workspace-level integration, live-driver, arch gates)
scripts/                 verify.sh verify.ps1 ci-local.sh worktree.sh release/* lib/*
docs/                    architecture/adr/*  user-guide  API.md  bilterm.1 (generated)  rebuild/
examples/  starter-packs/  assets/  fuzz/
```
`docs/bilterm.1`, shell completions, API method table (`docs/API.md`) and the MCP tool list are generated from the registry and diffed in a test (drift fails the gate).
