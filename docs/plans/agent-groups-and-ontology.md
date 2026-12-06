# Agent groups, teams and the bilterm domain ontology - design and implementation plan

Status: PLAN (OG0 = this docs/data PR; no Rust yet). Date: 2026-12-05.
Companion data: [`ontology/`](../../ontology/README.md) (4-tier realist ontology, SKOS taxonomy, JSON Schemas, SHACL,
OpenCypher binding, examples) and `scripts/ontology-check.py` (validator, not wired into `scripts/verify.sh`).

Legend: MUST = gate for merge. SHOULD = default behaviour, configurable. DECISION = owner choice, recommendation given
in section 12.

## 1. Goals and non-goals

Goals:

1. **Manage work at any granularity.** One terminal (a pane and its PTY), any grouping of 1+ terminals, groups of
   groups, up to one top-level construct, the **agent grouping session**. Every operation that works on one pane today
   (send keys, prompt, interrupt, mail, status, focus) also works on any node of that hierarchy, with explicit fan-out
   rules.
2. **Teams.** A team is a group with a charter (goal) and roles: lead (arbiter), worker, reviewer, observer. The roles
   follow the DarkOS collaborative-swarm standard (sovereign lead arbiter, isolated workers, adversarial reviewer); bilterm
   adds a read-only observer.
3. **Use bilterm coordinates.** Members can be named by stable `pane_key`, or matched by coordinate patterns
   (`D:(W,S,Y,P)` with wildcards), agent kind, agent-mail name or another group.
4. **Ontologically enabled.** The domain is described by a 4-tier realist ontology rooted in BFO 2020 through the Common
   Core Ontologies (CCO): tier 1 BFO, tier 2 CCO, tier 3 the bilterm domain, tier 4 bindings (SKOS taxonomy, JSON
   Schemas, SHACL shapes, OpenCypher). The live graph is exportable as RDF (Turtle/JSON-LD) and Cypher, so other systems
   can consume bilterm state without bilterm-specific parsers. This follows the DarkOS 4-tier realist framework.

Non-goals (v1): automatic team formation or task decomposition (bilterm hosts and routes; it does not plan work);
cross-daemon grouping sessions (OG9, after fleet parity); a reasoner inside bilterm (export only; reasoning happens in
external tools); chat-bridge group verbs before CB3 is live (OG8).

## 2. Current state (what exists, what is missing)

| Need | Exists today | Gap |
|---|---|---|
| Atomic unit | `CompositePane` (`PaneId`), PTY per pane; coordinate level Y renders it as a "window" (`y<id>`), tmux panes are level P (`%N`) | No name for "a set of panes" other than a session. |
| Stable identity | `pane_key` = `<instance>.<pane id>.<spawn generation>` (`src/wm/pane_key.rs`, CB0) | Dies with the host process by design; persisted groups need a rebind hint (3.4). |
| Patterns | `TargetCoord` 5-tuple with `None` = wildcard, `WindowManager::resolve_coord` (`src/wm/coordinates.rs`) | `coord_of` hard-codes `d0`/`w1` (one WM = one workspace); daemon/workspace wildcards only become meaningful with fleet support (OG9). |
| Agent identity and state | `AgentState` working/blocked/idle/done/errored, `is_attention()` (`src/wm/agent_state.rs`); `[agents.<name>]` profiles = agent kind; agent-mail names | No aggregate over a set of agents. |
| Events | `agent.events` ring + long-poll, `states` filter (`src/wm/agent_events.rs`, `src/api/agent_events.rs`) | No `group` filter. |
| Messaging | Agent mail (`agent.send|broadcast|inbox|ack|wait`, `:agent broadcast --tree <subtree>` reserved but unimplemented: `subtree: _` in `agent_mail_apply.rs`) | No group addressing; `--tree` is the natural hook. |
| Interrupt / prompt | `agent.interrupt`, `agent.prompt`, `pane.send` with PROT, `!ECHO LOCK` and `--host-ptys` checks (`PTY_REQUIRED_METHODS` in `src/api/rpc_dispatch.rs`) | No fan-out, no confirmation step for many targets. |
| Hierarchy elsewhere | `SessionTree` (sessions, cycle-free branch/graft, `src/wm/session_tree.rs`); swarm DAG (`src/swarm/dag.rs`, cycle detection, caps) | Both are reusable patterns, neither groups panes. |
| Topology view | AGENTS window graph (`src/wm/agents_topology.rs`), agents list | Flat; no hierarchy rendering. |
| Semantics | None. Wire shapes are ad-hoc JSON built per RPC. | No ontology, no schemas, no export. |

## 3. Domain model

### 3.1 Taxonomy

```
AgentGroupingSession  (root; one per name per host; owns the group tree)
 |
 +-- Group  (1+ members; members are Terminals or Groups)
 |    +-- Terminal (static member: pane_key)
 |    +-- Selector (dynamic member: coordinate pattern | agent-kind | agent-name | group-ref)
 |    +-- Group  (nested; groups of groups, any depth up to the cap)
 |         +-- ...
 |
 +-- Team  (a Group + charter + roles)
      +-- charter: TeamCharter (goal text, optional plan/issue links)
      +-- roles:   LeadRole (exactly 1) | WorkerRole (0..n) | ReviewerRole (0..n) | ObserverRole (0..n)
      +-- members: Terminals, Selectors, Groups, sub-Teams

Terminal = one bilterm pane (CompositePane): a PTY plus the process tree running in it
           (a shell, an AI coding agent such as claude/codex/gemini, or any program)
```

Group kinds (SKOS concepts in `ontology/bilterm_taxonomy.skos.ttl`): `adhoc` (user-made set), `project` (same repo or
cwd), `wave` (one swarm wave), `swarm` (one swarm run), `team`, `grouping-session` (the root). Kinds are labels for
display and filtering; they never change behaviour except `team` (roles, charter) and `grouping-session` (root).

### 3.2 Tree, not DAG (MUST)

The **containment** hierarchy (group has subgroup) is a forest: every group has at most one parent and the root of
every tree is an `AgentGroupingSession`. Cycles are impossible by construction (a move that would make a group its own
ancestor is refused, same rule as `SessionTree::graft`).

**Terminals** may belong to many groups (a pane can be in `project:bilterm` and in `team:review`). So the full
membership graph is a DAG whose internal nodes form a tree; only the leaves are shared.

Why not a DAG of groups:

- Rollups and fan-out need one answer to "how many times is pane X reached through group G". With a tree, a pane is
  reached once per distinct path, and dedup by `pane_key` at the root of the operation is enough. With a group DAG,
  diamond paths make counts and "who sent this" attribution path-dependent.
- Paths are addresses: `review/backend/workers` names exactly one group. A DAG needs ids instead of paths in every
  surface (colon commands, chat, drawer), which is worse for humans.
- Rendering in the drawer and AGENTS window is a tree; a DAG would need duplication markers.
- The real need behind "a group in two places" is served by a **group-ref selector** (`group:<path>`): a dynamic member
  that includes another group's resolved terminals at evaluation time. It is reference, not containment, so it does
  not change the tree. Evaluation keeps a visited set and a depth cap (8) and reports `cycle` instead of looping.

### 3.3 Members and selectors

| Member form | Colon / RPC syntax | Kind | Resolves to |
|---|---|---|---|
| Pane key | `key:<instance>.<id>.<gen>` / `{"pane_key": ...}` | static | that pane while alive, else `stale` |
| Pane id (input sugar) | `#12` | static | converted to the pane's `pane_key` at add time |
| Coordinate pattern | `coord:d0:w1:main:*` / `{"coord": "..."}` | dynamic | `WindowManager::resolve_coord`; `None` levels are wildcards |
| Agent kind | `kind:claude` / `{"agent_kind": "claude"}` | dynamic | panes whose matched `[agents.<name>]` profile is that kind |
| Agent name | `name:reviewer-1` / `{"agent_name": ...}` | dynamic | panes registered under that agent-mail name |
| Agent state | `state:blocked` / `{"agent_state": "blocked"}` | dynamic, filter only | narrows another selector (never alone, see below) |
| Group ref | `group:<path>` / `{"group_ref": "..."}` | dynamic | the referenced group's resolved panes |
| Subgroup | (created inside the group) | containment | the child group's resolved panes |

Selectors compose with `and` inside one selector object (`{"coord": "d0:w1:main:*", "agent_kind": "claude"}`) and with
`or` across selector entries. `agent_state` is a filter: a selector made only of `agent_state` is refused, because its
membership would churn every tick and make write fan-out unpredictable.

Resolution (`Group::resolve(&WindowManager) -> Resolution`):

1. Static members: each `pane_key` -> `resolve_pane_key` -> live `PaneId` or `stale(reason)`.
2. Dynamic selectors: evaluated against live panes now.
3. Subgroups and group refs: recursive, visited set, depth cap.
4. Union, dedup by `pane_key`, stable order (drawer order, then `PaneId`).

The result lists live members and, separately, stale static members with their reason, so surfaces can show them.

### 3.4 When panes die or regenerate

- **Dynamic members** follow the live state: a closed pane disappears, a new pane that matches joins.
- **Static members** never silently move to another pane. A closed pane, a reused id (generation mismatch) or a new host
  instance (restart, live transfer) all make the member `stale`. Stale members stay in the group (visible as `gone`) until
  pruned (`:group prune`) or rebound.
- **Persisted static members carry a rebind hint**: the last coordinate, agent-mail name, agent kind and title.
  `:group rebind <path>` (all surfaces) proposes matches by hint and applies only unique ones. Automatic rebind on load is
  a DECISION (section 12, item 4); recommended default `manual`, opt-in `auto-unique-name` (rebind only when exactly
  one live pane carries the same agent-mail name).
- **Fan-out snapshots**: a write operation resolves once and freezes the list of `pane_key`s in its plan (section 4.2).
  Execution re-checks each key; a pane that closed or regenerated in between is skipped and reported, never replaced.

### 3.5 Teams and roles

A team is a group with:

- a **charter**: goal text (<= 2 KiB), optional links (issue, plan path, branch), optional due/expiry;
- **role assignments**: `(member, role)` pairs. A role is borne by one terminal (the agent running in it), and is scoped to
  one team: a pane can be a worker in team A and the reviewer in team B.

| bilterm role | DarkOS collaborative-swarm role | Authority in bilterm |
|---|---|---|
| `lead` | Sovereign lead agent / arbiter | Exactly one per team (MUST, SHACL-checked). Default recipient of team mail and of worker `done` events; may run team fan-out without per-target confirmation up to the cap when `[groups] lead_may_fanout = true`. |
| `worker` | Collaborative worker agent | Receives dispatched work; its `done`/`blocked` events roll up to the lead. |
| `reviewer` | Adversary reviewer (doubt-driven auditor) | Receives review requests (`:team review`); excluded from `team send` fan-out unless `--include reviewers`. |
| `observer` | (bilterm addition) | Read-only: sees rollups and events, never a fan-out write target, may be a human-attached pane. |

Bilterm records and routes roles; it does not enforce git permissions (a worker's commit rights are the business of the
swarm/worktree layer and of the repository). The lead can be a human-driven pane.

### 3.6 The agent grouping session and bilterm's existing hierarchy

```
Daemon (D)  -- one host process; owns PTYs when started with --host-ptys
 +-- Workspace (W)  -- one WindowManager
      +-- Session (S)  -- named layout of windows (live, parked or saved)
           +-- Window (Y)  -- one CompositePane (PaneId, pane_key)
                +-- Pane (P)  -- tmux pane %N inside a linked window, else the implicit p1

AgentGroupingSession "default"  (overlay, owned by the Daemon, persisted in its state dir)
 +-- groups and teams whose members point at Windows/Panes anywhere under that Daemon
```

- The grouping session is an **overlay**, not a new level of the coordinate tuple. Coordinates address where a terminal
  is; groups say what it is working on. Moving a window to another session does not change its group membership (its
  `pane_key` is unchanged).
- **Scope**: one daemon (host). It may span every workspace and session of that daemon. Cross-daemon grouping waits for
  fleet parity (OG9).
- **Cardinality**: several named grouping sessions per daemon, one active (DECISION 3; recommended).
- **Lifetime**: persisted (section 7); survives restarts with stale static members as described in 3.4.
- **Relation to `SessionTree`**: none structurally. A grouping session may record an optional `home_session` used for
  `:group reveal` defaults.

### 3.7 Caps (MUST)

| Cap | Default | Hard max |
|---|---|---|
| Grouping sessions per daemon | 8 | 32 |
| Groups per grouping session | 128 | 512 |
| Depth (root = 0) | 6 | 8 |
| Direct members + selectors per group | 64 | 256 |
| Resolved terminals per operation | 32 (`max_fanout`) | 128 |
| Group-ref evaluation depth | 8 | 8 |

Names: `validate_safe_name` plus `[A-Za-z0-9._-]{1,64}` per path segment, `/` as separator, max 8 segments.

## 4. Operations on any node

Every operation takes a **target node**: a pane (`#id`, `key:`, coordinate) or a group path (`@<path>` in colon form,
`{"group": "<path>"}` in RPC). A pane is treated as a group of one, so one code path serves both.

### 4.1 Operation table

| Operation | Fan-out semantics | Single-pane equivalent |
|---|---|---|
| `status` (rollup) | Counts per `AgentState` over resolved members; **worst state** wins for the node badge: `errored > blocked > done > working > idle > none`; `attention = blocked + errored + done`; stale count. Recursive per subgroup so each tree node has its own rollup. | `agent.list` row |
| `events` | `agent.events { group }` filters the existing ring by membership resolved at delivery time; event carries `groups: [path]` (all groups of this grouping session containing the pane). | `agent.events` |
| `send` / `prompt` | Resolve, freeze plan, confirm, deliver the same text to each target through the single-pane path (`pane.send` / `agent.prompt`), sequential, per-target result. | `pane.send`, `agent.prompt` |
| `interrupt` | Same as send with ETX through `agent.interrupt`. Confirm threshold applies (interrupting many agents is destructive to their work). | `agent.interrupt` |
| `approve` | Refused for groups in v1 (approval must be read per prompt). | `agent.approve` |
| `mail` | `agent.broadcast` restricted to members with agent-mail names; members without a name get a pane-mail envelope only. One message id per recipient, `kind = "group"`, `group` field set. Implements the reserved `--tree`. | `agent.send` |
| `focus` | Focus the first attention member (by worst state, then order); repeated call cycles. | focus |
| `reveal` | Switch to the session holding the first member, unfold its drawer rows, flash all members' title bars. | `:coords locate` |
| `layout` | Later phase (OG6): open a transient tiled view of the members (read-only arrangement, no moves). | - |
| `export` | Serialize the node (and subtree) as JSON (wire schema), JSON-LD, Turtle or Cypher. | - |

### 4.2 Fan-out safety (MUST)

1. **Plan, then execute.** Every write fan-out (`send`, `prompt`, `interrupt`, `mail`) first builds a `FanoutPlan`:
   operation, text hash, frozen `pane_key` list, per-target pre-checks, expiry (30 s). RPC/MCP/CLI return the plan with a
   `plan_id` unless the call carries `confirm: "<plan_id>"`; the UI shows the plan in a confirm modal.
2. **Confirmation threshold.** Plans with more than `confirm_over` targets (default 1, so any multi-target write) need
   the explicit confirm step on every surface. `--yes` on the CLI and `confirm` in RPC are the only bypasses, and both
   still require the `plan_id` produced by the same call chain (no blind fan-out).
3. **Hard cap.** More than `max_fanout` resolved targets (default 32) is refused, not truncated.
4. **Per-target rules unchanged.** Each delivery goes through the single-pane path, so PROT, `!ECHO LOCK` and the
   no-`--host-ptys` refusal apply per target. Group ops accept no `allow_echo_lock` or `force` parameter. Refused targets
   are reported, the rest proceed (partial success is explicit in the result: `{delivered: [..], refused: [{pane_key,
   reason}], skipped_stale: [..]}`).
5. **Role filters.** Team fan-out excludes `observer` always and `reviewer` unless asked.
6. **Rate limit.** One fan-out plan per 2 s per source; per-target delivery counts toward the existing per-sender
   agent-mail limit for `mail`.
7. **Audit.** Every executed plan is written to the traffic log with `source`, `plan_id`, target count and outcome; the
   text itself only as a hash unless `[groups] log_text = true`.
8. **Host gating.** The new write methods join `PTY_REQUIRED_METHODS`.
9. **Chat bridge.** The bridge plan says "no broadcast verb in v1". Group targets stay unavailable to the bridge until
   OG8, and then only with `[bridge] allow_group_targets = true` (default false). The bridge's reply routing stays
   `pane_key`-only; a group plan from chat needs a second message `!confirm <plan_id>` from the same allowlisted user
   within the plan expiry.
10. **Write gate.** Group *definitions* (create/edit/delete) are local state, not `config.toml`, so they are not behind
    `allow_config_write`. Over RPC/HTTP/MCP they are allowed by default; `[api] allow_group_edit = false` disables them
    (DECISION 8).

## 5. Surfaces (UNI-R01)

All paths lower to two new `Action` variants executed by `WindowManager::apply`:

```rust
Action::Group(GroupOp)   // src/wm/groups/op.rs
Action::Team(TeamOp)     // src/wm/groups/team_op.rs
```

`GroupOp`: `New{path, kind}`, `Delete{path, recursive}`, `Rename{path, to}`, `Move{path, parent}`, `Add{path, member}`,
`Remove{path, member}`, `Prune{path}`, `Rebind{path, apply}`, `List{root}`, `Show{path}`, `Resolve{path}`,
`Status{path}`, `Send{target, text, mode}`, `Interrupt{target}`, `Mail{target, body}`, `Confirm{plan_id}`,
`Cancel{plan_id}`, `Focus{target}`, `Reveal{target}`, `Export{target, format}`, `UseSession{name}`.
`TeamOp`: `New{path, charter}`, `Charter{path, text}`, `Assign{path, member, role}`, `Unassign{path, member}`,
`Status{path}`, `Review{path, body}`.

| Surface | Form |
|---|---|
| Colon | `:group new <path> [--kind K]`, `:group add <path> <member>`, `:group rm <path> <member>`, `:group ls [root]`, `:group show <path>`, `:group status <target>`, `:group send <target> <text>`, `:group interrupt <target>`, `:group mail <target> <body>`, `:group confirm <plan>`, `:group focus|reveal <target>`, `:group prune|rebind <path>`, `:group export <target> [--format json|jsonld|ttl|cypher]`, `:group session use <name>`; `:team new <path> --charter "<text>"`, `:team assign <path> <member> lead|worker|reviewer|observer`, `:team unassign`, `:team status`, `:team review <path> <body>`. Tab completion for paths and member forms; palette entries; help lines. |
| RPC | `group.create|delete|rename|move|add|remove|prune|rebind|list|get|resolve|status|send|interrupt|mail|confirm|cancel|focus|reveal|export`, `group.session.list|use`; `team.create|charter|assign|unassign|status|review`. `agent.events` gains `group`; `agent.list` rows gain `groups: [path]`. Wire shapes = `ontology/schemas/*.schema.json`. |
| MCP | DECISION 6. Recommended: one new tool `bilterm_group` with an `action` enum covering group and team management and fan-out (tool count 35 -> 36), plus a `group` filter parameter on the existing `bilterm_agents_list` and `group` target on `bilterm_agent_control` (no new tools for those). Resource `bilterm://groups` (tree with rollups). |
| CLI | `bilterm group <sub> ...`, `bilterm team <sub> ...` (thin RPC wrappers; `--yes` performs plan + confirm in one invocation and prints both). |
| Keys | Leader chord prefix for groups (exact chord chosen in OG6 against the `KeyBinding` tables; must be free in both GUI and TUI): new group from focused pane, add focused pane to group (picker), group status, focus next attention member, send to group (opens prompt + confirm modal). |
| Mouse / UI | Drawer: a "Groups" section under the session list, tree rows with ASCII rollup badges `[!2 B1 W3]` (attention, blocked, working), click = focus member / expand, right-click menu = the colon ops, drag a window row onto a group row = add. AGENTS window: optional group-hull overlay in the graph and a tree mode in the list. Confirm modal lists every target with its pre-check verdict. |
| Inspector (F9) | Groups tab: raw resolution of the selected group (members, stale reasons, selector hits). |

Parity test (MUST per phase): the same op via colon, RPC, MCP, CLI and key reaches the same `Action` and state;
`every_action_is_reachable_from_keymap_colon_or_rpc` covers both variants; `tests/api_conformance.rs` table rows for
every new method.

## 6. Code layout (planned; every file <= ~800 lines, ARCH-R04)

| File | Responsibility |
|---|---|
| `src/wm/groups/mod.rs` | `GroupStore` on `WindowManager` (private field, ARCH-R02), accessors. |
| `src/wm/groups/model.rs` | `GroupingSession`, `Group`, `GroupKind`, `Member`, `Selector`, paths, caps, validation. |
| `src/wm/groups/resolve.rs` | Resolution, dedup, stale reasons, group-ref cycle guard. |
| `src/wm/groups/rollup.rs` | Per-node rollups, worst-state ordering. |
| `src/wm/groups/fanout.rs` | `FanoutPlan`, pre-checks, expiry, execution through single-pane paths. |
| `src/wm/groups/team.rs` | Charter, role assignment, exactly-one-lead rule. |
| `src/wm/groups/persist.rs` | TOML load/save via `secure_fs`, rebind hints, migration version. |
| `src/wm/groups/export.rs` | JSON, JSON-LD, Turtle, Cypher writers (no RDF crate; string templates validated by the ontology checker in tests). |
| `src/wm/groups/op.rs`, `team_op.rs` | `GroupOp`/`TeamOp` and `apply`. |
| `src/colon_command/parse_group.rs`, `execute_group.rs` | Colon grammar and executor. |
| `src/api/groups.rs` | RPC dispatch and JSON shapes. |
| `src/ui/groups_ui.rs`, `src/wm/drawer/groups.rs` | Drawer section, badges, confirm modal. |

## 7. Persistence

- `<private state dir>/groups/<grouping-session>.toml`, written with `secure_fs::write_private_file_atomic` (`0600`)
  inside an `ensure_private_dir` (`0700`) directory; every name through `validate_safe_name`.
- Contents: `format_version`, grouping session metadata, groups (path, kind, created/updated times), static members
  with rebind hints, selectors, team charters and role assignments. Never terminal output, never mail bodies.
- Load is tolerant: unknown fields ignored, unknown kinds load as `adhoc`, caps enforced (oversize files refused with a
  clear error, the file is left untouched).
- Size cap 256 KiB per file.

## 8. Ontology and interoperability

### 8.1 Tiers

| Tier | Content | Files |
|---|---|---|
| 1 | BFO 2020 (ISO/IEC 21838-2), imported by IRI, not vendored | `owl:imports <http://purl.obolibrary.org/obo/bfo.owl>` |
| 2 | Common Core Ontologies mid-level, imported by IRI, not vendored | `owl:imports` of the CCO mid-level module IRI |
| 3 | Bilterm domain: runtime artifacts, processes, agents, groups, teams, roles, states, ICEs | `ontology/bilterm_domain.ttl`, `ontology/bilterm_domain.logic` |
| 4 | Bindings: SKOS taxonomy, JSON Schemas (wire shapes), SHACL shapes, OpenCypher binding, JSON-LD context, examples | `ontology/bilterm_taxonomy.skos.ttl`, `ontology/schemas/`, `ontology/shapes/`, `ontology/bilterm_binding.cql`, `ontology/context.jsonld`, `ontology/examples/` |

The tier diagram, the IRI mapping to published CCO 2.0 and the validation commands are in `ontology/README.md`.

### 8.2 Realist modeling summary

| Bilterm thing | Ontological category | Parent |
|---|---|---|
| Daemon, Workspace, Session, Window, Pane, PTY (as running software artifacts) | material artifact (a portion of a computing device configured to function) | `cco:SoftwareSystem` / `cco:Artifact` |
| Terminal process, shell process, agent process, daemon process | process | `cco:AutomatedProcess` (-> `bfo:Process`) |
| AI coding agent (claude, codex, ...) as an acting thing | agent | `cco:AutonomousSoftwareAgent` |
| Group, team, grouping session | object aggregate of artifacts/agents | `bfo:MaterialEntity` |
| Group/team definition as stored and exchanged | directive ICE | `cco:DirectiveInformationContentEntity` |
| Team roles | role, borne by the agent in a pane, scoped to a team | `cco:AgentRole` (-> `bfo:Role`) |
| Agent state (working, blocked, ...) | quality of the agent | `cco:Quality` |
| State transition | process boundary | `bfo:ProcessBoundary` |
| Agent event record | descriptive ICE | `cco:DescriptiveInformationContentEntity` |
| Coordinate, pane key, selector | designative ICE | `cco:DesignativeInformationContentEntity` |
| Action, colon command, fan-out plan, charter, swarm plan | directive ICE | `cco:DirectiveInformationContentEntity` |
| Applying an action, a fan-out execution, an agent turn | act / process step | `cco:Act`, `cco:ProcessStep` |
| Mail message | ICE | `cco:InformationContentEntity` |

Contested choices are listed in section 12 (items 10-14).

### 8.3 IRIs and versioning

- Ontology namespace: `https://w3id.org/bilterm/onto#` (prefix `bilterm:`), ontology IRI `https://w3id.org/bilterm/onto`,
  version IRI `https://w3id.org/bilterm/onto/0.1.0`. A w3id redirect has to be registered before the IRIs dereference
  (DECISION 9).
- SKOS scheme: `https://w3id.org/bilterm/onto/taxonomy#`. Shapes: `https://w3id.org/bilterm/onto/shapes#`.
- **Instance IRIs are URNs, never dereferenceable**, and carry no host names or user names:
  `urn:bilterm:<instance>:pane:<pane id>.<generation>` (that is, `urn:bilterm:` + `pane_key` split), groups
  `urn:bilterm:<instance>:group:<grouping session>/<path>`, roles `...:role:<team path>/<member>/<role>`.
  The instance id is the random host instance id already used by `pane_key`.
- Versioning: semantic. Adding classes/properties = minor; renaming or re-parenting = major with `owl:deprecated` on the
  old term for one major version. Exports carry `bilterm:ontologyVersion`. JSON Schemas carry `$id` with the version and
  a `format_version` field in payloads.

### 8.4 Export

`group.export {target, format}` and `bilterm group export`:

- `json`: the wire schema (`ontology/schemas/group.schema.json` etc.).
- `jsonld`: the same JSON plus `@context` (`ontology/context.jsonld`), so the JSON payload *is* RDF.
- `ttl`: Turtle generated from the JSON-LD form.
- `cypher`: `MERGE` statements following `ontology/bilterm_binding.cql`.

Exports include only structure, rollups and states; never terminal output, prompts or mail bodies; cwd only as a
basename unless `[groups] export_full_cwd = true`.

## 9. Phases

Every phase: tests first; headless (`WindowManager::new_headless`); `scripts/verify.sh` PASS; files within ARCH-R04;
parity tests for every surface the phase adds.

| Phase | Scope | Exit criteria |
|---|---|---|
| OG0 (this PR) | Plan, ontology (tiers 3-4), schemas, shapes, examples, `scripts/ontology-check.py`. No Rust. | Validator passes on every file; bad example fails SHACL; owner review of decisions. |
| OG1 | `src/wm/groups/{mod,model,resolve}.rs`: model, paths, caps, selectors, resolution with stale reasons, group-ref cycle guard. Read ops `List/Show/Resolve` on colon, RPC (`group.list|get|resolve`), CLI, MCP (`bilterm_group` read actions). In-memory only. | Unit tests per selector form, dedup, depth/size caps, stale on close / id reuse / foreign instance; JSON output validates against `ontology/schemas` in a test (schema files embedded with `include_str!`). |
| OG2 | Mutations (`New/Delete/Rename/Move/Add/Remove/Prune`) on all surfaces; `persist.rs` with `secure_fs`; rebind hints; `Rebind` (manual). | Round-trip save/load; refusal of cycles, bad names, oversize files; parity test across surfaces; restart makes static members stale, `rebind` restores unique matches. |
| OG3 | `rollup.rs`, `group.status`, `agent.events {group}`, `groups` on `agent.list` rows. | Rollup ordering table test; event filter test with membership change mid-stream. |
| OG4 | Teams: `team.rs`, `TeamOp`, charter, roles, exactly-one-lead, role-scoped filters. | Lead uniqueness refusal; role per team; SHACL-equivalent rule tests mirrored from `ontology/shapes`. |
| OG5 | Fan-out writes: `fanout.rs`, plan/confirm/cancel, caps, per-target refusals, `PTY_REQUIRED_METHODS`, audit; `mail` implements `--tree`. | Tests: confirm required over threshold; cap refusal; PROT/echo-lock/no-host-ptys per target; stale skip between plan and execute; expiry; no `allow_echo_lock` accepted. |
| OG6 | UI: drawer Groups section, AGENTS window tree/hull, confirm modal, keys, mouse (click, menu, drag window onto group), focus/reveal, inspector tab; `layout` view. | Goldens (TUI + GUI renderer), mouse/key parity tests, real TUI drive. |
| OG7 | Export: `export.rs` (json, jsonld, ttl, cypher); `bilterm://groups` resource; optional `ontology-check` stage in verify (if DECISION 7 says so). | Exported example passes `scripts/ontology-check.py` (SHACL + schemas) in a test that skips cleanly when `uv` is absent. |
| OG8 | Chat bridge group targets (after CB3): `@group:<path>` targets, `!confirm <plan>`, `allow_group_targets` default false. | Bridge mock-transport tests for plan/confirm, refusal when disabled, per-target policy. |
| OG9 | Cross-daemon grouping sessions over the fleet (D/W levels real in `coord_of`); automated OntoLogic lint/solve of `bilterm_domain.logic` in the checker when an `ontologic` binary is available. | Fleet tests; logic lint stage. |

## 10. Test strategy

- Unit: selector parsing and matching table, path validation, caps, resolution with every stale reason, rollup order,
  plan expiry and confirm, team role rules.
- Integration: headless host with several panes and agent profiles; RPC conformance table rows for each new method; MCP
  tool list snapshot (count 36 if DECISION 6 accepted).
- Data: `scripts/ontology-check.py` (parse, schema validity, examples against schemas, SHACL good/bad, BFO rooting) on
  `ontology/`; exporter output fed through the same checks from OG7.
- UI: goldens for drawer rows and the confirm modal; parity tests (UNI-R01).

## 11. Threats considered

| Threat | Mitigation |
|---|---|
| One command reaches many agents by accident | Plan/confirm for >1 target, hard cap, observers excluded, rate limit. |
| Stale persisted group targets the wrong pane after restart | Static members bind by `pane_key` (fail closed); rebind only manual or unique-name opt-in. |
| Membership churn between preview and execute | Frozen `pane_key` list in the plan; generation re-check per target. |
| Group fan-out bypasses single-pane safety | Fan-out calls the single-pane path; no override params exist on group ops. |
| Selector loops (group refs) | Visited set and depth cap; `cycle` reported. |
| Export leaks secrets or host details | Structure only, URN instance IRIs from the random instance id, cwd basename only. |
| Oversize or hostile persisted file | 256 KiB cap, caps on counts, safe names, `0600`/`0700`. |

## 12. Owner decisions

1. **Tree vs DAG.** Recommended: containment tree with shared leaves (3.2); DAG-like reuse via `group:` selectors.
2. **Static member identity.** Recommended: `pane_key` plus rebind hint; never auto-move to another pane silently.
3. **Grouping sessions per daemon.** Recommended: several named, one active; default name `default`.
4. **Rebind on load.** Recommended: `manual`; opt-in `auto-unique-name`.
5. **Confirmation threshold.** Recommended: `confirm_over = 1` (any multi-target write confirms), `max_fanout = 32`.
6. **MCP shape.** Recommended: one new tool `bilterm_group` (35 -> 36) plus `group` params on existing tools.
   Alternative: zero new tools (group actions folded into `bilterm_agent_control` and `bilterm_agents_list`), at the
   cost of a less discoverable schema.
7. **Wire `scripts/ontology-check.py` into `scripts/verify.sh`?** Recommended: not now; add an optional stage in OG7 that
   runs only when `uv` is available and `ontology/` changed, and never downloads in verify (use a cached env).
8. **Group edits over RPC/MCP.** Recommended: allowed by default; `[api] allow_group_edit = false` to disable.
9. **Ontology namespace.** Recommended: register `https://w3id.org/bilterm/` (redirect to the repo's `ontology/`); the
   files use it already. Alternative: a project-owned domain.
10. **Runtime software things as material artifacts** (Daemon, Session, Window, Pane, PTY as `cco:Artifact`, i.e. the
    configured portion of the computing device) rather than as ICEs. Recommended as modeled; the stored layout or spec of
    the same thing is a separate directive ICE (`bilterm:SessionSpecification`, `bilterm:GroupSpecification`). The
    alternative (software objects as generically dependent continuants) loses "this pane, now, on this host" identity.
11. **Groups as material aggregates.** A group is modeled as an aggregate of the artifacts/agents it contains
    (`bilterm:AgentGroup` under `bfo:MaterialEntity`), with its persisted definition as a separate directive ICE
    (`bilterm:GroupSpecification`, linked by `bilterm:specifiedBy`). Contested because an all-stale group still
    "exists" in bilterm while, strictly, only its specification does. Recommended as modeled for v1: exports keep the
    group node and report `bilterm:liveMemberCount 0`; a strict profile that re-types such groups as specifications only
    can be added to the exporter later.
12. **Agent states as qualities.** `blocked`/`done`/`errored` could be argued to be dispositions or process outcomes.
    Modeled as determinate qualities of the agent (`bilterm:AgentActivityQuality` subclasses) with transitions as
    process boundaries. Recommended as modeled.
13. **AI agent as an agent.** The program in the pane is modeled as `cco:AutonomousSoftwareAgent` (from the DarkOS
    mid-level snapshot). Published CCO 2.0 has no such class; when moving to CCO 2.0 IRIs it maps to `cco:Agent`
    (`ont00001017`) only. Recommended: keep the snapshot class for now, map on the CCO 2.0 migration (DECISION 14).
14. **CCO version.** The ontology imports the DarkOS mid-level snapshot (CCO 1.5 namespace,
    `http://www.ontologyrepository.com/CommonCoreOntologies/`), which is what the DarkOS framework validates against.
    Published CCO 2.0 uses opaque IRIs (`https://www.commoncoreontologies.org/ont000...`). Recommended: keep the
    snapshot IRIs in tier 3 for framework compatibility, publish the CCO 2.0 equivalence table in `ontology/README.md`,
    and add an `owl:equivalentClass` bridge file once every mapped term is confirmed upstream.
15. **OntoLogic projection.** `ontology/bilterm_domain.logic` is written by hand against the OntoLogic grammar
    (`def-concept`, `def-relation`, `def-axiom`) and was checked once with the OntoLogic toolchain (lint passes; the SMT
    check reports SAT with every concept satisfiable). The toolchain is not a bilterm dependency. Recommended: keep the
    file, automate the lint/solve check in OG9 when the binary is available, and keep the TTL as the normative form.
