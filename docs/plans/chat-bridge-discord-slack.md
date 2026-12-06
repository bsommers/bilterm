# Chat bridge: native Discord and Slack integration - design and implementation plan

Status: CB0 and CB1 implemented; CB2-CB5 not started. Date: 2026-12-05.
Reference prototype: `bilterm-discord-bridge`, a standalone stdlib-only Python 3 Discord bridge kept outside this repo
(Gateway v10 client, fail-closed allowlist, reply routing, `unittest` suites). This plan ports its grammar, resolution
order and test vectors into bilterm, adds Slack, and closes the bilterm-side gaps the prototype had to work around.

Legend: MUST = gate for merge. SHOULD = default behaviour, configurable. DECISION = owner choice, recommendation given.

## 1. Goals and non-goals

Goals:

1. **Outbound notifications.** When an agent needs attention (`done`, `blocked`, `errored`), post a message to Discord
   and/or Slack that carries enough identity to route a reply without guessing: the canonical coordinate
   (`d0:wN:<session>:yM`), the pane ref (`wN:pM`), the agent kind and name, and the project (cwd basename; full cwd
   opt-in).
2. **Inbound two-way routing.** Allowlisted users can reply to an alert, or send an explicit command, and have it
   lowered to existing RPC methods: `agent.prompt`, `agent.approve`, `agent.interrupt` (new, section 4.1),
   `agent.last_turn`, `pane.list`, `coords.resolve`. Discord uses the Bot Gateway; Slack uses Socket Mode. Neither
   needs an inbound port, a public URL or a tunnel.
3. **Hard guardrails.** Fail-closed allowlists, token files only (never argv), refusal on `!ECHO LOCK` and PROT panes,
   `host_ptys` requirement for writes, ambiguity refusal, audit log.

Non-goals (v1): Microsoft Teams/Matrix/Telegram (the transport trait in 3.2 leaves room); slash-command apps with an
HTTP request URL (needs a public endpoint); file/image upload; multi-user tenancy (one bridge serves one local uid);
arbitrary RPC passthrough (the inbound surface is a fixed verb list, section 5.1).

## 2. Current state (what exists, what is missing)

| Need | Exists today | Gap |
|---|---|---|
| Canonical coordinates | `coords.format`, `coords.resolve` RPC + `bilterm coords` CLI (Phase 71) | None for formatting. Coords contain the session name, which `session.rename` can change: replies need a stable key too (4.3). |
| Prompt an agent | `agent.prompt` with `!ECHO LOCK` check, `allow_echo_lock` override | Bridge must never pass the override (5.4). |
| Approve | `agent.approve` (`answer` = yes/no/esc, `force`, `allow_echo_lock`) | None. Bridge never passes `force` or `allow_echo_lock`. |
| Interrupt | CLI `agent interrupt` lowers to `pane.send` with `\u0003` | No `agent.interrupt` RPC/Action, so no state check, no audit `source`, not an MCP tool (4.1). |
| Last turn | `agent.last_turn` (`max_bytes`) | Output is not redacted for chat egress (4.4). |
| Agent state | `AgentState` = working/blocked/idle/done/errored; `is_attention()`; watchdog events | No subscribe/stream for state transitions; a client can only poll (4.2). |
| PROT | `pane.send`/`agent.prompt` refuse read-only panes ("locked read-only (PROT)") | None; bridge also pre-flights for a clearer reply. |
| `host_ptys` | `DaemonSupervisor Start/New { host_ptys }`; host-owned PTYs survive GUI restart | Not reported per pane in `pane.list`; bridge cannot check it (4.3). |
| Token/runtime files | `secure_fs` (0700 dirs, 0600 atomic files, peer-uid check) | No helper that *reads* a secret and refuses wide modes/foreign owner (4.5). |
| Network | Local Unix socket + local HTTP only; no TLS or WebSocket client deps | Needed for Discord/Slack. Gated behind an opt-in feature (3.1). |

## 3. Architecture

### 3.1 Process and build shape

DECISION A (recommended): **separate process, same repo, opt-in feature.** A `bilterm bridge` subcommand compiled only
with `--features chat-bridge` (default OFF, like `dos`). It runs as an ordinary RPC client of a bilterm host over the
existing private `0600` Unix socket (same peer-uid check as `bilterm ctl`).

- Network credentials and TLS never live inside the GUI or session host. A bridge crash or reconnect storm cannot take
  a host down; a host upgrade (`daemon restart --live`) does not drop the bridge, which simply reconnects.
- Default builds keep "no outbound network" as a property. `docs/` and release notes state that only
  `chat-bridge` builds can talk to Discord/Slack.
- Alternatives considered: (B) in-host module: simpler wiring, but puts tokens and an internet-facing parser in the
  process that owns every PTY; rejected. (C) keep the Python prototype as the product: zero build cost, but it shells
  out to the CLI per command, cannot subscribe to events, and duplicates parsing outside the `Action` model; keep it as
  a prototype/reference and for herdr only.

New deps, feature-gated only: `tokio-tungstenite` (rustls, webpki roots) for Gateway/Socket Mode WebSockets, and a
small rustls HTTP client for REST (Discord REST/webhooks, Slack Web API). Pin versions; add to `cargo deny`/SBOM;
no native-tls.

### 3.2 Modules (`src/bridge/`, every file under ~800 lines, ARCH-R04)

| File | Responsibility |
|---|---|
| `mod.rs` | `bilterm bridge` entry, supervisor loop, reconnect/backoff, shutdown. |
| `config.rs` | `[bridge]` config parse + validation (fail-closed, 5.2). |
| `secrets.rs` | Token file loading via `secure_fs::read_private_secret` (4.5); zeroize on drop. |
| `transport.rs` | `trait ChatTransport { connect, next_event, post, reply, edit }` + `InboundMessage`/`OutboundAlert` types. Mock transport for tests. |
| `discord.rs` | Gateway v10 (HELLO, heartbeat + jitter, IDENTIFY/RESUME, `MESSAGE_CREATE`), REST `channels/{id}/messages`, webhook post. |
| `slack.rs` | Socket Mode (`apps.connections.open`, envelope ack within 3 s, `events_api` `message` events, reconnect on `disconnect`), `chat.postMessage` with `thread_ts`, incoming webhook post. |
| `parse.rs` | Platform-neutral command grammar (5.1), ported from the prototype's `parser.py` with its test vectors. |
| `resolve.rs` | Target resolution + ambiguity guard (5.3). |
| `gate.rs` | Allowlist, loop guard, rate limit, size limits, per-verb policy (5.2, 5.4). |
| `notify.rs` | Event subscription -> alert formatting -> post; reply map writes (4.2, 6). |
| `reply_map.rs` | `platform message id -> stable pane key` store, `0600`, TTL (4.3). |
| `audit.rs` | JSONL audit log (5.6). |

### 3.3 Uniform surfaces (UNI-R01)

The bridge is a client, so every inbound verb lowers to an existing (or new, section 4) RPC method; nothing new is
reachable only from chat. Bridge control surfaces:

- CLI: `bilterm bridge init|check|run|status|test-notify [--dry-run]`.
- RPC on the host: `bridge.status` is NOT added to the host (the bridge is not the host). `bilterm bridge status`
  reads the bridge's own `0600` status file in the runtime dir.
- Colon command `:bridge status` and the F9 inspector show the status file (connected platforms, last event, counts of
  refused messages by reason) when present, via `Action::BridgeStatus` -> `WindowManager::apply`.

## 4. Bilterm-side changes (land first, useful without the bridge)

**Status: CB0 implemented** (branch `feat/cb0-rpc-gaps`). Each subsection below ends with an "As built" note where the
implementation differs from or refines the design.

### 4.1 `agent.interrupt` RPC + `Action::AgentInterrupt`

- Params: `selector` | `pane_id`, `source`. Sends ETX through the same path as `agent.prompt`, so PROT and
  `!ECHO LOCK` refusals apply (Ctrl-C into a `sudo` prompt is harmless, but one rule is simpler to audit than two).
- Returns `{pane_id, coord, prev_state}`. CLI `agent interrupt` switches to it; MCP exposes it as a tool.
- Tests: headless WM, interrupt on working/idle/PROT/echo-lock panes; CLI lowering test updated.
- [x] Done. As built: `src/wm/agent_interrupt.rs`; colon `:agent interrupt [PANE]`; MCP is the `interrupt` action of the
  existing `bilterm_agent_control` tool (the MCP tool count stays 35). The PROT / `!ECHO LOCK` checks are the same rules
  as `agent.prompt` (no `allow_echo_lock` override is accepted). `source` is validated (1-64 chars `[A-Za-z0-9._:@#-]`;
  widened from 32 in CB1 so `bridge:discord:<20-digit snowflake>` fits)
  and recorded in the traffic log. The result also carries `pane_key` and `source`. Also gated by the no-`--host-ptys`
  daemon check like `agent.prompt`.

### 4.2 `agent.events` subscription

- Long-poll in the `agent.wait` style (parked waiter, no blocking of the serve loop): `agent.events { since: seq,
  timeout_ms, states?: [..] }` -> `{ seq, events: [{seq, at_ms, pane_id, pane_key, coord, pane_ref, kind, name,
  project, from, to}] }`.
- Backed by a bounded ring (e.g. 1024 events) fed from `AgentState` transitions; a client that falls behind gets
  `{ gap: true }` and resyncs from `agent.list`.
- Debounce: collapse `working -> idle -> working` flaps under a configurable window (default 2 s) so chat does not
  spam.
- Tests: transitions produce events in order; gap reporting; parked waiter wakes on event and on timeout.
- [x] Done. As built: ring in `src/wm/agent_events.rs` (on the agent tracker, fed by `update_agent_states`), RPC and
  parking in `src/api/agent_events.rs` + `AgentWaiters` (shared with `agent.wait`, same 64-waiter cap). Debounce is
  `[agents.events] debounce_ms` (default 2000, max 60000): a `working <-> idle` flip is held for the window and a
  reversal inside it cancels; a held flip followed by an attention state publishes one merged event (`working ->
  blocked`). `since` omitted = events after now; `timeout_ms` default 10000, max 30000; `states` filters on `to`. The
  response also has `instance` (the host instance id) and `since`; `gap: true` is also returned when `since` is ahead of
  the ring (cursor from an earlier host process). `kind` = matched `[agents.<name>]` profile, `name` = agent-mail name
  or identity token, `project` = base name of the pane's tracked cwd, `from` is `null` on a pane's first sighting.
  Parked waiters re-evaluate agent states on the 50 ms wait tick, so events flow on PTY-less headless daemons too.

### 4.3 Stable pane identity and `host_ptys` reporting

- `pane.list`/`agent.list` add `pane_key` (host instance id + pane id + spawn generation) and `host_ptys: bool`.
  `coords.resolve` accepts `pane_key`. A reply to an alert routes by `pane_key`; the coordinate is shown to humans and
  re-resolved only as a cross-check (rename-safe; refuses if the pane was closed and its id reused).
- Serde additions are `#[serde(default)]` so old clients still parse.
- [x] Done. As built: `pane_key` = `<16-hex random instance id>.<pane id>.<spawn generation>`, the generation being a
  process-wide serial assigned when the pane object is constructed (`CompositePane::spawn_generation`), so a host restart,
  a live session transfer or an id reuse all invalidate old keys (fail closed). Besides `coords.resolve {pane_key}`,
  every RPC that resolves its target through `target_pane` (`agent.prompt|approve|interrupt|last_turn`, `pane.send`, ...)
  accepts `pane_key`. `agent.list` here is the agent-mail list RPC (`agent.list`); `agents.list` (the AGENTS window
  summary) has no per-pane rows and is unchanged. `host_ptys` is true when the workspace is a `--host-ptys` session host
  and the pane has a local PTY child. The fields are JSON-built (no serde structs), so no `serde(default)` was needed.

### 4.4 Egress redaction for chat

- `agent.last_turn` gains `redact: bool` (bridge always sets it). It runs each line through `pane::redact::classify`
  and drops `Exclusion::Secret` lines, replacing them with `[redacted]`, then caps to `max_bytes`.
- Alerts include no terminal output by default; `notify.include_excerpt = true` adds a redacted excerpt of at most
  `excerpt_lines` (default 6).
- [x] Done (the `last_turn` part; `notify.*` belongs to the bridge, CB2). As built: `redact: true` also masks the
  `command` field when it classifies as a secret, and the result carries `redacted: bool`. CLI `--redact`.

### 4.5 `secure_fs::read_private_secret(path) -> io::Result<Zeroizing<String>>`

- Opens with `O_NOFOLLOW`, `fstat`s the open fd (no TOCTOU), refuses unless owner == euid and mode & 0o077 == 0, trims
  one trailing newline, refuses empty files and files > 4 KiB. Windows: refuses unless the ACL grants only the current
  user (same check `secure_fs` uses for runtime dirs).
- [x] Done on unix. As built: `src/secure_fs/private_secret.rs`; returns `PrivateSecret` (no `zeroize` dep exists, so a
  small wrapper overwrites its buffer with volatile writes on drop; `Debug` never prints it; `expose()` reads it). Also
  opens with `O_NONBLOCK` so a FIFO cannot stall the read, and refuses non-UTF-8. Trims one `\n` (or `\r\n`).
  TODO: Windows/non-unix currently returns `ErrorKind::Unsupported`; `secure_fs` has no ACL check to reuse today (its
  Windows paths only create directories), so the owner-only ACL check must be written before the bridge ships there.

## 5. Security model

### 5.1 Inbound verb list (fixed; anything else is ignored)

| Chat form | RPC | Notes |
|---|---|---|
| `!help` | none | Static text. |
| `!list` | `pane.list` / `agent.list` | Agents only by default; `!list all` adds shells. Shows coord, pane ref, kind, state, project. |
| `!coords <coord>` | `coords.resolve` | Read-only. |
| `!last <target>` | `agent.last_turn { redact: true }` | Size-capped. |
| `!prompt <target> <text>` / reply text | `agent.prompt` | Never `allow_echo_lock`. |
| `!approve <target> yes\|no\|esc` | `agent.approve` | Only if state is `blocked`; never `force`. |
| `!interrupt <target>` | `agent.interrupt` | |
| `!send <target> <text>` | `pane.send` | OFF by default (`allow_raw_send = false`): it reaches plain shells. |

Slack accepts the same verbs with `!` (no slash-command app in v1). Unprefixed text is ignored unless it is a reply
(Discord `message_reference`, Slack `thread_ts`) to an alert the bridge itself posted.

### 5.2 Fail-closed gate (runs before parsing)

All MUST:

1. Config refuses to start unless `allowed_user_ids` and `allowed_channel_ids` are non-empty and well-formed (Discord
   snowflakes; Slack `U`/`W` user and `C`/`G`/`D` channel ids). Slack also requires `allowed_team_ids`; Discord
   requires `allowed_guild_ids` unless DM-only. No wildcards, no "any".
2. Drop if author is a bot, a webhook, or the bridge itself (loop guard); drop Slack `subtype` messages
   (`bot_message`, `message_changed`, ...). Edits are never executed.
3. Drop if user, channel, and guild/team are not all allowlisted. No reply to unauthorized senders (no oracle); count
   it in status and audit.
4. Per-user rate limit (default 10 commands/min, burst 3) and `max_prompt_chars` (default 4000).
5. Reject messages older than 60 s at receipt (replay after reconnect).

### 5.3 Target resolution and ambiguity

Order (from the prototype, `router.py`): reply-map `pane_key` -> full coordinate (`coords.resolve`) -> exact pane ref
(`wN:pM`) -> `@selector` (`@claude`, `@blocked`, ...) -> exact agent name or project (with `_`/`-` folding) ->
substring of title/project.

- Exactly one match executes. Zero or more than one refuses and replies with up to 10 candidates as coordinates plus
  a copyable `!prompt <coord> ...` line. Selectors that can match many (`@blocked`) are refused for write verbs unless
  they resolve to one pane. No broadcast verb in v1.
- Substring matching (step 6) is read-only (`!last`, `!list`); write verbs need step 1-5 precision.

### 5.4 Per-pane write policy

Checked by the bridge before the call (for a useful reply) and enforced again by the host (authoritative):

- `!ECHO LOCK`: refuse. The bridge has no code path that sets `allow_echo_lock`; a unit test asserts the serialized
  params never contain it.
- PROT (read-only lock): refuse.
- `host_ptys`: with `require_host_ptys = true` (default) write verbs only target panes on hosts started with
  `--host-ptys`. Those PTYs outlive GUI restarts and `daemon restart --live`, so a remote prompt is never lost to a
  front-end restart, and in-process classic GUI panes (where the user may be typing locally) are off-limits by
  default.
- Agent panes only: write verbs refuse panes with no detected agent unless `allow_shell_targets = true`.
- Optional `allowed_projects` glob list narrows targets further.

### 5.5 Tokens

- Only from files: `bridge.discord.token_file`, `bridge.slack.bot_token_file` (`xoxb-`), `bridge.slack.app_token_file`
  (`xapp-`, `connections:write`), webhook URLs in `*_webhook_file` (a webhook URL is a credential). Read with
  `read_private_secret` (4.5). No `--token` flag; env vars only name a file path, never hold the token.
- Never logged, never in panics (`Debug` impls print `***`), never in the audit log, never in status files.
- Least privilege. Discord: intents `GUILD_MESSAGES | DIRECT_MESSAGES | MESSAGE_CONTENT`; permissions View Channel,
  Send Messages, Read Message History only. Slack scopes: `chat:write`, `channels:history`, `groups:history`,
  `im:history` (only those actually used), plus the app-level token.

### 5.6 Audit log

- JSONL at `<state dir>/bridge/audit.jsonl`, `0600`, rotated at 10 MiB x 5. One line per inbound message that passed
  the transport layer: `at`, `platform`, `team/guild`, `channel`, `user`, `message_id`, `verdict`
  (`executed|refused:<reason>|dropped:<reason>`), `verb`, `resolved {pane_key, coord}`, `rpc`, `rpc_result`
  (ok/error string), `text_sha256`, `text_len`.
- Prompt text itself is NOT logged unless `audit.log_text = true`. Outbound alerts are logged with the same ids so a
  reply can be traced to the alert it answered.
- Host side: the RPC `source` field is set to `bridge:<platform>:<user id>`, so host logs and the agent bus show the
  origin.

### 5.7 Threats explicitly considered

| Threat | Mitigation |
|---|---|
| Stolen chat account sends prompts | Allowlist limits blast radius to allowlisted channels; PROT, `!ECHO LOCK`, host_ptys and agent-only policies; rate limit; audit; `!send` off by default. Document: treat the chat account as having shell-adjacent power. |
| Agent output exfiltrates secrets into chat | No output in alerts by default; redaction on `!last`; byte caps. |
| Prompt injection from agent output posted to chat, echoed back | The bridge never acts on its own or bot messages; only humans on the allowlist trigger verbs. |
| Reply routed to the wrong pane after rename/close | Route by `pane_key`; refuse on generation mismatch. |
| Token leakage via argv, logs, core dumps | Files only, `0600`, zeroize, redacting `Debug`; document disabling core dumps for the service. |
| Gateway replay/duplicate delivery | Dedupe by message id (LRU 1024), 60 s age limit. |
| Webhook URL in config committed to git | Webhook URLs only in `0600` files; `bridge check` warns if a token file is inside a git work tree. |

## 6. Outbound alert format

Same content on both platforms; markup per platform.

```text
**claude done** · `my-project` · [d0:w1:main:y2] `w1:p2`
<optional redacted excerpt, 6 lines max>
Reply to this message to prompt the agent. `!last` `!approve yes` `!interrupt`
```

- Coordinate in brackets is the human/parse form; the authoritative route is the reply map entry written when the
  alert is posted (`message_id -> pane_key`, TTL 7 days, `0600`).
- Delivery: webhook mode (outbound only, no reply routing, since no bot sees replies) or bot mode (REST post as the bot;
  required for reply routing). Discord replies use `message_reference`; Slack uses `thread_ts` and posts follow-ups in
  the thread.
- Which transitions alert: default `blocked`, `errored`, `done`; configurable; per-agent mute via
  `[[bridge.notify.mute]]`. Debounced per pane (4.2).

## 7. Configuration sketch

```toml
[bridge]
enabled = true
require_host_ptys = true
allow_raw_send = false
allow_shell_targets = false
max_prompt_chars = 4000

[bridge.notify]
states = ["blocked", "errored", "done"]
include_excerpt = false
show_full_cwd = false

[bridge.discord]
mode = "bot"                       # "bot" | "webhook"
token_file = "~/.config/bilterm/bridge/discord.token"
allowed_guild_ids = ["<guild id>"]
allowed_channel_ids = ["<channel id>"]
allowed_user_ids = ["<user id>"]
notify_channel_id = "<channel id>"

[bridge.slack]
mode = "bot"
bot_token_file = "~/.config/bilterm/bridge/slack-bot.token"
app_token_file = "~/.config/bilterm/bridge/slack-app.token"
allowed_team_ids = ["T..."]
allowed_channel_ids = ["C..."]
allowed_user_ids = ["U..."]
notify_channel_id = "C..."

[bridge.audit]
log_text = false
```

`bilterm bridge init` writes this with placeholders and creates empty `0600` token files; `bilterm bridge check`
validates everything in 5.2 and 5.5 and connects once without sending.

## 8. Phases

| Phase | Scope | Exit criteria |
|---|---|---|
| CB0 (done) | Section 4: `agent.interrupt`, `agent.events`, `pane_key` + `host_ptys` in listings, `last_turn` redaction, `read_private_secret`. No network. | verify PASS; new RPCs in MCP tool list and CLI; headless tests for each. |
| CB1 (done) | `chat-bridge` feature, `src/bridge/` skeleton, config + secrets + gate + parse + resolve with a mock transport. Port prototype parser/router test vectors. | Mock-transport integration tests cover every row of 5.1, 5.2, 5.3, 5.4; default build unchanged (`cargo tree` shows no new deps without the feature). |
| CB2 | Outbound: Discord + Slack webhook mode, then bot mode with reply map. | `bridge test-notify` posts to a test channel; alert golden tests per platform. |
| CB3 | Discord inbound (Gateway v10, resume, heartbeat, intents). | Live test in a private guild: reply-to-alert prompt, `!approve`, `!interrupt`, refusal paths, reconnect after network drop. |
| CB4 | Slack inbound (Socket Mode, envelope ack, threads). | Same matrix as CB3 in a private workspace. |
| CB5 | Hardening: audit rotation, status surfaces (`:bridge status`, inspector), docs (`docs/chat-bridge.md` setup guide for both platforms), systemd/launchd unit examples. | verify PASS; security review against section 5.7; docs reviewed. |

### 8.1 CB1 as built

- [x] Feature `chat-bridge = []` (default OFF). **No new dependencies**: `cargo tree -e normal` is identical with and
  without the feature (SHA-256 for the audit `text_sha256` is a small local implementation, not `sha2`).
- [x] `src/bridge/`: `mod.rs`, `config.rs`, `secrets.rs`, `transport.rs`, `parse.rs`, `resolve.rs`, `gate.rs`,
  `audit.rs`, plus `rpc.rs` (`HostRpc` seam + `SocketRpc`, which reuses the `bilterm ctl` request code over the
  `unix:` socket only), `engine.rs` (gate -> parse -> rate limit -> resolve -> policy -> RPC -> reply, one audit line
  per message) and `cli.rs`. The `ChatTransport` trait is synchronous for now; `MockTransport` records posts,
  replies and edits.
- [x] CLI `bilterm bridge init|check|run [--config PATH]`, dispatched before the tokio runtime like `attach-proxy`.
  Config file: `$XDG_CONFIG_HOME/bilterm/bridge/bridge.toml` (else `~/.config/...`), a `[bridge]` table with unknown keys
  rejected. `init` writes the section-7 sketch (0600, dir 0700) with absolute token paths and creates empty 0600 token
  files; it refuses to overwrite without `--force`. `check` reports `[x]`/`[!]`/`[~]` lines and exits 1 until every
  placeholder id and token file is valid (the empty files fail `read_private_secret`). `run` refuses with "no
  transport configured in this build phase" unless `--mock`, which reads `InboundMessage` JSON lines on stdin and
  drives the real pipeline against the live host (`--socket PATH` overrides the endpoint).
- [x] Gate (5.2): `webhook`/`bot`/`self`/`edit`/`subtype` loop guard, then user, channel and guild (Discord; a DM
  needs `is_dm` and no guild; `dm_only = true` makes guild ids optional and refuses guild messages) or team (Slack),
  then age (`max_age_secs`, default 60, both directions), dedupe (LRU 1024) and a raw size cap; all silent drops.
  The rate limit (`rate_per_minute` 10, `rate_burst` 3, exact integer token bucket per platform+user) applies only to
  parsed commands, so chatter does not consume it. `max_prompt_chars` (4000) refuses with a reply.
- [x] Parse (5.1): verbs and aliases from the prototype (`!p`, `!ls`, `!stop`, `!int`, `!h`) plus `!coords` and
  `!list all`; approve answers normalised to `yes|no|esc`. A reply target is taken only when `reply_to.from_bridge`.
- [x] Resolve (5.3): writes and reads always call the host with the resolved pane's `pane_key` (never a selector the
  host would re-resolve). `@selector` is evaluated by the bridge over the `pane.list` snapshot so that every match is
  seen (the host's selector picks the first). In CB1 the reply map is in memory (`Bridge::remember_alert` /
  `post_alert`); persistence with TTL is CB2 (`reply_map.rs`). Without a reply-map entry the alert text is the fallback
  (bracketed coordinate, else the backticked project of the header line).
- [x] Write policy (5.4) order: `!send` disabled -> `!ECHO LOCK` -> PROT -> `host_ptys` -> agent-only ->
  `allowed_projects` (`*` globs) -> `!approve` needs `blocked`. To pre-flight in one call, `pane.list` gained
  `coord`, `project`, `agent`, `read_only`, `echo_lock` (additive; see docs/API.md).
- [x] Audit (5.6): `<state dir>/bilterm/bridge/audit.jsonl`, 0600, rotated at 10 MiB x 5; `text` only with
  `audit.log_text = true`.
- [~] Host `source`: every bridge RPC carries `source = bridge:<platform>:<user id>`, but today only `agent.interrupt`
  validates and records it; `agent.prompt`/`agent.approve`/`pane.send` accept and ignore it (their traffic log entry
  says `api`). Recording it there is a small follow-up (CB2 or CB5).
- Tests: unit tests in every `src/bridge/*` module (ported parser/allowlist/router vectors) and
  `tests/cb1_chat_bridge.rs` (mock transport + headless host, one test per row of 5.1-5.4; its `HostRpc` asserts no
  call ever carries `allow_echo_lock` or `force`). `scripts/verify.sh` stage `bridge` (also in `g:lint`) runs clippy
  and both test sets with `--features chat-bridge`.

## 9. Test strategy

- Unit: grammar (ported vectors + new Slack thread cases), resolver precedence and ambiguity, gate decisions table-
  driven (user/channel/guild/team/bot/webhook/edit/age), token file mode/owner/symlink refusals, param serialization
  never containing `allow_echo_lock`/`force`.
- Integration: mock transport + headless host (`WindowManager::new_headless`) driving real RPCs; PROT, echo-lock,
  non-host_ptys, closed-pane/reused-id refusals.
- Protocol: recorded Gateway and Socket Mode frames (sanitized ids) replayed against the clients, including
  reconnect, `RESUME`, `INVALID_SESSION`, Slack `disconnect` envelopes.
- Live (manual, per release): private Discord guild and Slack workspace checklist in `docs/chat-bridge.md`.

## 10. Open decisions for the owner

1. Process shape (3.1): recommended separate `bilterm bridge` process behind `chat-bridge`.
2. `require_host_ptys` default true (recommended) vs allowing in-process GUI panes.
3. Whether CB0 ships on its own first (recommended: it improves `agent interrupt` and gives MCP clients an event
   stream regardless of chat).
4. Python prototype after CB3: archive it, or keep it for herdr targets only.
