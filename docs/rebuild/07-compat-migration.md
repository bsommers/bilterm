# 07 - Migration and Compatibility

Rule of thumb: the rebuild is a drop-in replacement for 3.5.0 for existing users, scripts, agents and installers. Anything on disk or on the wire that 3.5.0 wrote or reads must keep working. Behavioural changes that fix a quirk (see `02`) are allowed only where listed there, and each ships with an alias or deprecation notice for at least one minor release. Version numbering: the rebuild continues the 3.x line (first release 3.6.0 or 4.0.0 at the owner's choice, see decision D-19); wire/file versions below do NOT change unless stated.

Source of truth for the constants quoted here: the 3.5.0 tree (`src/secure_fs.rs`, `src/api/*`, `src/attach/*`, `src/daemon/*`, `src/wm/session.rs`, `scripts/*`). Re-verify each against `origin/main` of the original repo at build time; if a value differs, the original wins.

## 1. Files and directories

### 1.1 Config
| Item | Compat requirement |
|---|---|
| Path | `-c/--config FILE`, else `$XDG_CONFIG_HOME/bilterm/config.toml` (empty value ignored), else `$HOME/.config/bilterm/config.toml` on ALL OSes including macOS and Windows (Windows uses `HOME`; no `%APPDATA%` fallback in 3.5.0). Rebuild may additionally look at `%APPDATA%\bilterm\config.toml` on Windows only when the primary is absent. |
| Format | TOML. Every key accepted by 3.5.0 (`01` CFG- items, ~75 flat fields plus sections such as `[api]`, `[agents.watchdog]`, `[keys]`, `[traffic]`, `[clipboard]`) MUST still be accepted with identical meaning and default. Renamed/re-sectioned keys are read via an alias table `legacy_key -> new_key`; writing (`:config save`, `:set`) emits the NEW spelling and keeps comments (`toml_edit`). |
| Missing file | defaults plus fresh-install Obsidian appearance profile (as 3.5.0 `fresh_install()`). |
| Invalid | 3.5.0: report and fall back to all defaults. Rebuild: per-key fallback with key path and line in the message; startup never fails (Q on silent drop; class FIX). |
| Custom fonts | `~/.config/bilterm/fonts` or `%APPDATA%\bilterm\fonts` |
| Validation | `keys.validate()`, `agents.watchdog.validate()` rules preserved |
| Unknown keys | preserved on `:config save` (3.5.0 may drop them) |

### 1.2 State, sessions, history, logs
| Item | Path and format |
|---|---|
| State base | `$XDG_STATE_HOME/bilterm` else `~/.local/state/bilterm`; Windows log dir `%LOCALAPPDATA%\bilterm\logs`; last resort private runtime dir |
| Sessions dir | config `session_dir` override else `<state>/sessions/`; files mode 0600 |
| Session file | `<name>.toml` = `SavedWorkspaceSession`, field `format_version: u32`; current `SESSION_FORMAT_VERSION = 1`; files without the field read as 0 and upgrade on next save; files newer than the reader support are refused with a message and NOT overwritten |
| Session order | `session_order.toml` |
| Layout profile meta | `layout_profile_meta.toml` (`default_profile`, `active_profile`); per-profile `<profile>.toml` in the same dir; profile `default` cannot be deleted; built-ins `default, single, dual-v, dual-h, main-side, quad, cascade` |
| History | custom dir from config else `<state>/history/` (0600); selection by `-s/--session` / `history_session` |
| Snapshots (RPC/MCP) | `-S/--snapshot-dir` else `<state>/snapshots/`; policy `Confined` = single file name, no traversal, no symlink; else `<runtime>/snapshots` |
| Journal | `<journal_dir>/<slot>.toml` and `latest.toml`, `JOURNAL_SCHEMA_VERSION = 1` |
| Log | `<log dir>/bilterm.log` (3.5.0: single never-rotated file; rebuild adds size rotation but keeps the name and the `RUST_LOG` contract) |
| Clipboard images | `<runtime>/clipboard-images/` (0600, content-hash names, orphans swept at start) |
| DOS data | `$XDG_DATA_HOME` / `%LOCALAPPDATA%` based (`dos/paths.rs`); manifest with pinned sha256, `TODO` entries refused |
| Migration | Rebuild reads all of the above unchanged. Provide `bilterm doctor migrate [--dry-run]` (P10-3) which reports every legacy key/file it would rewrite; it never runs automatically and never deletes. Session files are only rewritten when the user saves. |

### 1.3 Runtime directory and sockets (unix; sockets 0600, peer uid checked via SO_PEERCRED)
Runtime dir: `$XDG_RUNTIME_DIR/bilterm` if absolute, else `<temp_dir>/bilterm-<euid>`; mode 0700; existing dir must be a real directory owned by euid with no group/other bits, else `PermissionDenied` (never chmod'd). `BILTERM_RUNTIME_DIR` is set only when spawning a takeover host.

| Path under runtime dir | Purpose | Compat |
|---|---|---|
| `bilterm.sock` | default headless socket (`DEFAULT_SOCK`) | keep |
| `instances/<pid>.sock` | live socket of foreground TUI/GUI, advertised to children as `BILTERM_SOCKET` | keep |
| `daemons/daemon-<name>.sock` | named daemon socket; name `^[A-Za-z0-9_-]{1,64}$` | keep |
| `daemons/daemon-singleton.lock`, `daemons/daemon-<name>.lock` | start lock / pid file | keep |
| `daemons/<name>.json` | `DaemonRegistryEntry` {id, name, pid, version, started_at_ms, socket_path, sessions_count, panes_count, agents_count, last_heartbeat_ms, rss_bytes?} | keep field names; additive fields only; readers ignore unknown fields |
| `daemons/<name>.sup`, `daemons/<name>.stop` | supervisor record, deliberate-stop marker | keep |
| `host-<name>.state` | `HostState` JSON, `HOST_STATE_VERSION = 1`, 0600 atomic, unknown fields tolerated | keep |
| `host-<name>.attach.sock` | attach protocol socket | keep |
| `host-<name>.xfer.sock`, `.takeover.sock`, `.takeover.log` | live transfer/takeover (unix only) | keep |
| `bilterm-http.token` | HTTP bearer token (hex of 32 random bytes, 0600) | keep |

Socket path limit: `MAX_SOCKET_PATH_BYTES = 103`. 3.5.0 returns a hard error when exceeded (macOS temp dirs ~50 bytes made tests fail, issue #190). Rebuild: when `<runtime>/...` would exceed the limit, fall back to a short per-user directory (e.g. `/tmp/bilterm-<euid>` created 0700 under the same ownership checks) and record the real endpoint in the registry JSON `socket_path` so older clients resolve it via the registry. PR #192 implements this in the original line; port its behaviour and tests (`daemon_*`).

Windows: no unix sockets. Default listen `TCP 127.0.0.1:7370` (`DEFAULT_TCP_LISTEN`) with required bearer token file; `private_*` helpers degrade to plain creation (owner decision D-16 on ACL hardening). Attach/xfer/takeover are unix-only in 3.5.0 (decision D-13: named pipes later).

## 2. Wire protocols (no breaking changes)

| Surface | Constants (3.5.0) | Rebuild |
|---|---|---|
| Attach | magic `b"BTHS"`, `HEADER_LEN` 12, `ATTACH_PROTO_VERSION` u16 = 1; `HOST_PROTO_MIN` 1, `HOST_PROTO_MAX` = 1; flags `FLAG_BINARY` 0b01 (known), `FLAG_COMPRESSED` 0b10 (not in `KNOWN_FLAGS`, rejected); 23 `MsgType`s; client exit `EXIT_PROTOCOL` = 5; `Bye{kicked}` for `attach.kick` | identical bytes. New message types require a protocol bump to 2 and a negotiation window (host accepts 1..=2). Re-read `frag` details in `01` ATT- items for per-message layouts. |
| Live transfer | `XFER_VERSION = 1` | identical |
| Host state | `HOST_STATE_VERSION = 1` | identical |
| JSON-RPC | version "2.0", newline-delimited, max line 1 MiB, auth error code -32001, TCP requires `auth.login` first, constant-time token compare | identical; method names preserved (about 175, see `01` RPC- items) with identical params/results; additive fields only |
| HTTP | loopback only; `POST /rpc`, `GET /events` (SSE), `GET /health`; body 1 MiB, head 16 KiB, 64 header lines; Host must be loopback; Origin same-origin or exactly `--cors-origin`; SPA via `--web-dir` (file cap 32 MiB, confined); web surface default port 8088; WS frame cap 1 MiB, idle timeout 90 s, pump 50 ms | identical |
| Web view-model | `CONTRACT_VERSION = 1`; agent capabilities `input, resize, kill, history, broadcast`; max 64 web clients | identical |
| MCP | `protocolVersion` "2024-11-05"; `serverInfo.name` "bilterm-mcp", version = build version; capabilities tools(listChanged false), resources(subscribe false, listChanged false); methods `initialize, ping, tools/list, tools/call, resources/list, resources/read`; resource errors -32002 not found / -32001 too large; list page size 100; `instructions` = embedded agent guide | identical. 34 tool names preserved verbatim (list in `01` MCP- items): `bilterm_agent_control, bilterm_agent_mail, bilterm_agents_demo, bilterm_agents_list, bilterm_browser, bilterm_canvas, bilterm_clipboard, bilterm_colon_command, bilterm_coords_format, bilterm_coords_resolve, bilterm_daemon, bilterm_dos, bilterm_drawer_preview, bilterm_editor, bilterm_exec_command, bilterm_find, bilterm_fleet_exec, bilterm_inspect_pane, bilterm_keys, bilterm_remote_connect, bilterm_remote_link, bilterm_repaint, bilterm_run_playbook, bilterm_send_keys, bilterm_session_find, bilterm_session_map, bilterm_speech, bilterm_traffic, bilterm_video, bilterm_voice, bilterm_web_surface, bilterm_window_manage, bilterm_workspace_fontsize, bilterm_workspace_status`. The `:mcp` TUI console is NOT the MCP server (rename pending, D-08). |
| API output ring | ring 256 KiB, chunk 64 KiB, history limit 2,000 | identical |

Version negotiation rules for any future change: additive JSON fields only; removal needs one release of dual support; error codes are never reused.

Differential tests (`05` section 11) replay recorded 3.5.0 transcripts to prove compatibility.

## 3. Command-line and environment compat

- All 3.5.0 flags and subcommands remain (`01` CLI- items). Renames (for example distinguishing `attach <socket>` from session re-attach) keep the old spelling as a deprecated alias that prints one-line notice on stderr; remove not before the next major.
- Exit codes preserved (attach protocol mismatch = 5). New exit codes are only added.
- Environment variables read: `BILTERM_TOKEN_FILE, BILTERM_DAEMON, BILTERM_SOCKET, BILTERM_PANE_ID, BILTERM_WORKSPACE_ID, BILTERM_INSTANCE_PID, BILTERM_ORCHESTRATOR_PANE, BILTERM_GUI (1 force GUI, 0 force TUI), BILTERM_RELAUNCHED, BILTERM_TERMINAL (+TERMINAL), BILTERM_KEEP_CONSOLE, BILTERM_RUNTIME_DIR, BILTERM_SHELL_INTEGRATION, BILTERM_ORIG_ZDOTDIR, BILTERM_NO_BROWSER, BILTERM_BROWSER_CDP, BILTERM_BROWSER_GFX, BILTERM_BROWSER_SYNTHETIC, BILTERM_BROWSER_ALLOW_FILE, BILTERM_CHROME_PATH, BILTERM_SYNTHETIC_MEDIA, BILTERM_RENDER_CACHE, BILTERM_LIMIT_BACKEND, BILTERM_LIMIT_POLL_MS, BILTERM_LIMIT_GRACE_MS, BILTERM_SAY_PLAYER, BILTERM_SAY_WAV, BILTERM_DOS_FLOPPY`; test-only `BILTERM_DOS_SMOKE, BILTERM_DOS_SMOKE_DIR, BILTERM_EXPECT_CLIPBOARD_IMAGE`; build-time `BILTERM_BUILD_VERSION`; installers `BILTERM_GITHUB_REPO, BILTERM_RELEASE_BASE_URL, BILTERM_API_BASE_URL, BILTERM_FEATURES, BILTERM_RELEASE_TRIPLES, PREFIX, ZIG_DIR, WIN_DEVVM_DIR, PYTHON`; plus `RUST_LOG`. All keep names and semantics. New variables use the `BILTERM_` prefix and are documented in the man page (generated), fixing the stale ENVIRONMENT section (documents only 3 vars today).
- Env passed to child shells and agents: `BILTERM_PANE_ID`, `BILTERM_WORKSPACE_ID`, `BILTERM_SOCKET`, `BILTERM_INSTANCE_PID`, `BILTERM_ORCHESTRATOR_PANE` must remain set so agent tooling and `bilterm ctl` inside a pane keep working. A stale `BILTERM_SOCKET` is detected with an error (preserve).

## 4. Version string and build metadata

`BILTERM_VERSION` precedence (build.rs): env `BILTERM_BUILD_VERSION` (release scripts; leading `v` stripped) > `git describe --tags --match 'v[0-9]*' --dirty --always` (must start with a digit after `v`) > `CARGO_PKG_VERSION`. `bilterm --version` prints `bilterm <version>` (installers verify it starts with `bilterm `); `--version --verbose` adds commit (12 chars), dirty flag, commit date, rustc, target, profile, features. Pre-release suffixes such as `-rc7` preserved. Also exported: `BILTERM_GIT_COMMIT, BILTERM_GIT_DIRTY, BILTERM_COMMIT_DATE, BILTERM_RUSTC, BILTERM_TARGET, BILTERM_PROFILE, BILTERM_FEATURES`. Rebuild: Cargo.toml is the single hand-edited version; man header and flake version are generated or tested (ARCH-R10).

## 5. Release assets and installers

- Target triples: `x86_64-unknown-linux-gnu` (zigbuild, glibc floor 2.28), `x86_64-unknown-linux-musl`, `aarch64-unknown-linux-musl` (static), `aarch64-apple-darwin`, `x86_64-apple-darwin`, `x86_64-pc-windows-msvc`, `aarch64-pc-windows-msvc`. No `aarch64-unknown-linux-gnu` in 3.5.0; installer detection only knows `<arch>-unknown-linux-gnu` or `<arch>-apple-darwin` (musl and aarch64 gnu gap: fix by teaching `install.sh` to fall back to musl on aarch64 Linux; class FIX).
- Archive names: versioned `bilterm-<tag>-<triple>.tar.gz` (unix) / `.zip` (Windows); unversioned installer alias `bilterm-<triple>.tar.gz|zip` (copy of versioned); DOS variant `bilterm-<tag>-dos-<triple>.*` with NO unversioned alias so `latest` never changes. Contents: directory `<archive-name>/` containing `bilterm` (`bilterm.exe`, mode 0755 on unix), `README.md`, `LICENSE`, `CHANGELOG.md`. Windows zips must use `/` separators (built via Python shutil or bsdtar, never `Compress-Archive`). macOS binaries ad-hoc signed (`codesign --force --sign -`); installer strips xattrs and re-signs ad hoc. No notarisation or GPG/cosign today.
- Checksums: single asset `SHA256SUMS`, lines `<hex>  <filename>` sorted by filename, merged with existing release content at upload (stale lines for re-uploaded files dropped). Installers verify SHA-256 (`sha256sum`/`shasum -a 256`; PowerShell `Get-FileHash`); mismatch aborts; missing sums file or entry only warns.
- Installer URLs: `https://github.com/<repo>/releases/latest/download/bilterm-<triple>.tar.gz` or `.../download/<tag>/...`; API fallback scans releases for the newest carrying the asset.
- Install scopes `install.sh`: `--local` (default `~/.local/bin`, `~/.local/share/applications`), `--cargo`, `--global` (`/usr/local`), `--prefix DIR`; options `-b -s -t --no-desktop -u -f -n`. `install.ps1`: `-Local -Cargo -Prefix -BinaryOnly -FromSource -Tag -Archive -NoDesktop -Uninstall -Force -DryRun`; PATH, App Paths (Win+R), Start Menu. Releases ship prebuilt binaries and the installer never silently runs `cargo build` (owner decision).
- Release repo slug is configurable (`BILTERM_GITHUB_REPO`); do not hard-code a user name in new scripts beyond the default.
- Man page, completions (bash, zsh, fish) and desktop file via `-M`, `-C`, `--desktop-file`; generated in the rebuild.

## 6. Documented behaviours that scripts and agents depend on

1. `scripts/verify.sh` result contract (single line, `target/verify/` tree) because agents parse it.
2. `bilterm ctl workspace.status` and `ctl` auto-start of the default daemon when nothing answers (never for named targets).
3. `bilterm --mcp` stdio server startup with `AutomationControlPlane::new_headless(24, 80)` semantics (initial size 24x80).
4. `agents-md` output (embedded agent guide `docs/agent-guide.md`) because MCP `instructions` embed it.
5. Colon command names and aliases in `01` CMD- items: keep every alias (users have muscle memory). Removing an alias needs owner approval.
6. Keybindings in `01` KEY- items: defaults unchanged unless a quirk is explicitly marked FIX with owner approval (key conflicts, Linux F-key routing).
7. Layout profile and session names.

## 7. Deprecation policy

Deprecated spellings print one stderr notice per process, are documented in CHANGELOG under "Deprecated", and are removed no earlier than the next major version. Anything removed without notice is a bug.
