# Thin-client host feature parity (PR 4 of `thin-client-ui.md`)

Goal: every feature that works in the in-process UI `WindowManager` must work in a PTY-owning host (`WindowManager::new_host`, `bilterm --headless --host-ptys`). Status: **ok** (already worked, verified), **fixed** (gap closed here, host-only, in-process unchanged), **gated** (explicit limitation, tracked issue).
Tests: `tests/host_parity.rs` (integration, one test per row) and `src/wm/host_parity.rs` (unit). Helpers: `src/wm/host_parity.rs`.

| Feature | In-process | Host (before) | Status | Test | Follow-up |
|---|---|---|---|---|---|
| HTTP / WS / SSE API | `--http` on a headless server | same `AutomationControlPlane` over the host WM | ok | `api_rpc_serves_a_host` | |
| JSON-RPC / ctl | live socket | daemon socket, `host_tick` pumps | ok | `api_rpc_serves_a_host` | |
| MCP (`--mcp`) | n/a | stdio server owns a private model-only WM | gated | | #222 |
| Artifact Studio / editor (`editor.*`) | editor panes | works, no headless gate | ok | `editor_scratch_and_artifact_work_in_a_host` | |
| Speech / STT events | `drain_stt_events` each UI tick | never drained in the host loop | fixed (`ui_housekeeping_tick`) | `speech_stt_surfaces_answer_in_a_host` | #223 (devices) |
| TTS / voice RPC | RPC | answers | ok | same | #223 |
| Media canvases (browser/video) | `tick_media_canvases` in `poll_all_ptys` | same path | ok (cells) | `media_canvas_rpcs_answer_in_a_host` | #227 (pixels) |
| Recording (pane + workspace) | `poll_recording_caps`, recorder | same path | ok | `recording_starts_and_stops_in_a_host` | #227 |
| tmux link (`ssh -CC`) | real ssh transport, jitter, nonce marker | `headless_mode` gate: no transport, no jitter, fixed state marker | fixed (`model_only_panes`, `runs_ui_effects`) | `host_link_state_marker_is_a_nonce_but_model_only_stays_fixed` | |
| Remote (link) pane split | pty-less pane | host spawned a local shell | fixed | `remote_pane_split_never_spawns_a_local_shell_in_a_host` | |
| SSH profile pane | live `ssh` PTY | model-only gate: ssh never launched | fixed | `ssh_profile_pane_is_a_live_pty_in_a_host` | |
| Fleet / `fleet.*` | registry | registry | ok | | |
| Clipboard registry | `sync_clipboard_records` | same path | ok | `clipboard_registry_round_trips_in_a_host` | |
| OS clipboard tap / image paste | OS clipboard | no desktop in host | fixed for thin clients (PR 9): `Ctrl+V` image capture is client-side and uploaded; `:paste image` still reads the host clipboard | `sideband_route_tests`, `thin_client_e2e::ctrl_v_uploads_*` | #224 |
| Agents / Mission Control HUD, watchdog, traffic | `tick_agent_ui`, `traffic_tick` | same path | ok | `agents_hud_and_traffic_tick_in_a_host` | |
| Find flash, pane mail, attention, origin badges | per UI tick | not ticked in host | fixed (`ui_housekeeping_tick` from `host_tick`) | `housekeeping_tick_is_safe_on_an_idle_host` | |
| Cursor blink / light-cycle | UI only | gated off (`!headless`), composed frame static | fixed (`runs_ui_effects`) | `predicates_separate_host_from_model_only_and_ui` | |
| Quake quick terminal | live shell | dead model-only pane | fixed | `quick_terminal_owns_a_real_shell` | |
| Scrollback governor | real memory probe | fixed probe: no pressure handling | fixed | covered by `new_host` | |
| `:daemon` / `:dos` long jobs | worker + status | synchronous, blocks the host loop | fixed for client-originated commands (`runs_background_jobs`); RPC callers stay synchronous | `predicates_...` | |
| Config load / themes / drawer | `config.toml` at start | host used built-in defaults | fixed (`load_host_config`, `apply_host_config`) | `config_theme_and_drawer_settings_reach_the_host` | #226 (key profile, empty session) |
| Config reload | none (start only) | none | gated (no feature in either) | | #225 |
| Drawer, menus, modals | rendered by compositor | PR 1 | ok | `drawer_and_menus_render_in_a_composed_host_frame` | |
| Session save / restore, layout profiles | disk under session dir | persistence skipped (no `session_dir`) | ok with `[session_dir]` set in config (now loaded); default stays in-memory: pinning it changes end-of-session transfer semantics (breaks `tests/auto_reattach.rs`), so persistence by default is PR 8 | `session_save_and_restore_persist_from_a_host` | PR 8 journal |
| Kept-host adoption / transfer | auto-reattach | `serve_transfers` in `host_tick` | ok | `tests/session_transfer.rs`, `tests/auto_reattach*.rs` | PR 7 |
| `web.open` | opens browser | URL reported, no browser | ok (client opens) | | |

Counts: 13 ok, 10 fixed, 3 gated (MCP, OS clipboard, config reload), plus follow-up issues #222-#227. PR 9 later moved image paste for thin clients to the client (OS clipboard row).
