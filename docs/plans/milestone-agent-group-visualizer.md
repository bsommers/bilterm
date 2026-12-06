# Milestone: agent group visualizer (GROUPS window) - design and implementation plan

Status: IN PROGRESS (AV0 done; AV1..AV6 wait for their OG phases). Date: 2026-12-05. Phase prefix: `AV`.
Depends on: [`agent-groups-and-ontology.md`](agent-groups-and-ontology.md) (branch `docs/agent-groups-ontology`,
phases OG0..OG9; called "the OG plan" below). Index: [`milestones-index.md`](milestones-index.md).

Legend: MUST = gate for merge. SHOULD = default behaviour, configurable. DECISION = owner choice, recommendation in
section 10.

## 1. Goals and non-goals

Owner request: "we'll need an agent group visualizer for this work on ontologies, agent groups, etc. so we can interact
with, control, organize, view".

Goals:

1. **View.** One window that shows the agent grouping session as a tree (default) or a node-link graph: grouping session
   -> groups/teams -> subgroups -> terminals (panes), with each node's status rollup badge.
2. **Organize.** Create, rename, move and delete groups; add a pane to a group by dragging it (from the tree, from the
   drawer, or by a window title-bar grip drag) onto a group node; remove a member.
3. **Control.** Fan-out actions on any node (send, prompt, interrupt, mail, focus, reveal) through the OG fan-out plan and
   confirm step. Never a bypass of the OG safety rules.
4. **Status rollup.** Worst-state badge per node, live update from `agent.events`.
5. **Ontology browser (read-only).** Browse the tier-3 domain classes and SKOS taxonomy from `ontology/`, and see the
   selected node's ontological typing and its export (JSON-LD/Turtle) as read-only text.

Non-goals (v1): editing the ontology; a reasoner; cross-daemon groups (OG9); chat-bridge group verbs (OG8); 3-D or
force-directed physics layouts (the graph view uses a deterministic layered layout so goldens are stable).

## 2. Current state (what exists, what is missing)

| Need | Exists today | Gap |
|---|---|---|
| Pairwise agent graph | AGENT TRAFFIC window: `src/wm/agents_window.rs` (785 lines; `NodeKey` :57, `GraphScene` :133, `GraphLayout` :177, `AgentsWindowState` :386, node drag `AgentsDrag::Node` :373-383), ops `src/wm/agents_window_ops.rs` (425), `AgentsOp` `src/wm/agents_cmd.rs:8`, renderers `src/ui/agents_ui.rs` (458), `src/ui/agents_gui.rs` (308), `src/ui/graph_raster.rs` (714), input `src/input/agents_window.rs` (278). | Edges are "who talked to whom"; no hierarchy, no groups. `agents_window.rs` is near the soft limit, so a group tree must not be added to it. |
| Traffic topology | `src/wm/agents_topology.rs` (231): `PairRecord` :52, `Topology` :117 (`record` :124, cap 256 pairs), fed by `TrafficBus` (`src/wm/traffic.rs:20`); colon `:agents topology|fade|demo` (`src/colon_command/execute_agents_topology.rs:15`). | Counts only; no RPC for the topology itself. Usable as an optional "talks to" edge overlay in the graph view. |
| Per-agent status | `AgentState` working/blocked/idle/done/errored (`src/wm/agent_state.rs:33`); flat summary `agents_list_summary` (`src/wm/agents_list.rs:170`) behind RPC `agents.list` / MCP `bilterm_agents_list` (`src/api/mcp.rs:92`). | No per-session or per-group rollup. |
| Per-pane tiles | Mission Control HUD: `src/wm/agents_hud.rs` (459, `AgentsHudState` :55), `src/wm/mission_control_hud.rs` (632, `MissionControlHud` :236, approve gated on `Blocked` + pane generation), `src/ui/agents_hud_ui.rs`. | Grid of panes, not a hierarchy. The visualizer links to it ("open HUD filtered to this group", later). |
| Groups / teams | Nothing in code. Designed in the OG plan (`GroupStore`, `Action::Group(GroupOp)`, `Action::Team(TeamOp)`, `src/wm/groups/*`). `:agent broadcast --tree` is parsed but ignored (`src/wm/agent_mail_apply.rs:208`, `subtree: _`). | Everything; OG1..OG7 provide the model, the visualizer is a view and controller over it. |
| Window pattern | Floating panel recipe (guide 6c) and the Traffic Monitor clone (guide 6f): state `src/wm/traffic_monitor.rs` (`TrafficMonitorOp` :55, `colon_form` :107), geometry `src/wm/traffic_monitor_geometry.rs` (`TrafficLayout::compute` :186, `hit` :263), `src/ui/traffic_monitor_{ui,gui}.rs`, `src/input/traffic_monitor{,_keys}.rs`, `src/colon_command/parse_traffic.rs`, `src/api/rpc_traffic.rs`. | Copy it. |
| Keyboard ownership | `KeyboardOwner` (`src/wm/keyboard_focus.rs:19-35`), routing order `WINDOWS: [KeyboardOwner; 12]` (:39). | New variant `GroupView`. |
| Dock | `DockPanel` {AgentsList, AgentsTraffic, SessionMap, Clipboard, Traffic} (`src/wm/panel_dock.rs:17`). | New `DockPanel::Groups`. |
| Drag a pane onto a target | Window grip drag (`src/wm/window_drag.rs`, `DropZoneKind` :19-26, `zone_at` :138-152) and drawer row drag (`src/wm/drawer/drag.rs`, `drawer_drop_action` :65-105). | A new drop target kind: a group node. |

The OG plan's OG6 phase lists "AGENTS window tree/hull" and "drawer Groups section ... drag a window row onto a group
row = add". This milestone takes over the tree view and the drag-to-group rule so they are built once (section 8).

## 3. Design

### 3.1 The GROUPS window

A floating side window (guide 6c pattern), title `GROUPS`, dockable (`:arrange`), pinnable, maximizable. Two panes
side by side (splitter like AGENT TRAFFIC):

```
+- GROUPS  [tree|graph]  session: default ----------------------- [_][^][X] -+
| v default                       [!3 B1 W4]  | Node: review/backend          |
|   v project:bilterm (project)   [!1 W3]     | kind: team   lead: w1:p2      |
|     > #12 claude  w1:p2  working            | members: 4 (1 gone)           |
|     > #14 codex   w1:p4  blocked  !         | rollup: errored 0 blocked 1   |
|   v review (team)               [!2 B1]     |   done 1 working 2 idle 0     |
|     v backend (group)           [B1 W1]     | charter: "land CB1 ..."       |
|       #15 claude reviewer  done             | [send] [interrupt] [mail]     |
|       key:...  gone (closed)                | [focus] [reveal] [export]     |
+---------------------------------------------+-------------------------------+
| Enter=open  Space=expand  a=add pane  n=new  r=rename  d=delete  /=filter   |
+-----------------------------------------------------------------------------+
```

- **Tree view** (default): rows are nodes; badges are ASCII only: `[!<attention> B<blocked> W<working> E<errored>
  D<done>]`, zero counts omitted, `gone` for stale static members, role letters `L/W/R/O` for team members.
- **Graph view**: deterministic layered layout (root at top, depth = layer, order = tree order), boxes and orthogonal
  connectors drawn with the existing chrome glyph sets; GUI uses `src/ui/graph_raster.rs` primitives (lines, boxes) but
  not the AGENT TRAFFIC `GraphScene`. Optional overlay of `agents_topology` "talks to" edges (dim, toggled with `t`).
- **Detail pane**: the selected node's kind, members, rollup, charter/roles (teams), and action chips. Chips lower to
  `Action`s (mouse = click, keys = letter, colon = the same `:group ...` command).
- **Ontology tab** (AV6): third view mode `onto`, a class tree (BFO/CCO roots collapsed, tier-3 classes expanded) with
  definition text; selecting a live node in tree/graph view and pressing `o` jumps to its class.

### 3.2 Data flow

- The window never owns group data. It reads a `GroupViewModel` built each frame (or on change) from:
  - AV0: sessions + panes + `AgentState` (implicit tree "session -> window", no OG needed);
  - AV1+: `GroupStore` resolution (OG1 `Group::resolve`) and rollups (OG3 `rollup.rs`).
- Every mutation and every action is an `Action::Group(GroupOp)` / `Action::Team(TeamOp)` from the OG plan, or a
  `GroupViewOp` that only changes view state (selection, expand, mode, rect). So RPC/MCP callers can do everything the
  window does without the window open.
- One JSON builder, `WindowManager::group_view_json(root, depth)`, backs `:groupview show`, RPC `groupview.tree` and the
  MCP read (same pattern as `traffic_group_json`).

### 3.3 Vocabulary

`Action::GroupView(GroupViewOp)` (one new variant, view state only):

`Toggle | Open | Close | Blur | Dismiss | Focus | Mode(Tree|Graph|Onto) | Select(NodeRef) | Expand(NodeRef) |
Collapse(NodeRef) | ExpandAll | CollapseAll | Filter(String) | Root(Option<GroupPath>) | Move{dx,dy} | Resize{dw,dh} |
SetRect | Maximize | Split(pct) | TopologyOverlay(bool)`.

`NodeRef` = `Session(String)` (AV0) | `Group(GroupPath)` | `Pane(pane_key)` | `OntoClass(String)`.
`colon_form()` is the exact inverse of the parser (round-trip test, as in `parse_traffic.rs`).

Organizing and control actions are OG verbs, not new ones:

| Gesture in the window | Lowers to |
|---|---|
| Drop pane on group node | `Action::Group(GroupOp::Add { path, member: Member::PaneKey(..) })` |
| Drop group on group node | `GroupOp::Move { path, parent }` (cycle refused by OG2) |
| `n` / chip "new" | `GroupOp::New { path, kind }` (name from the rename dialog) |
| `r` | `GroupOp::Rename` (reuses `src/wm/rename_dialog.rs`) |
| `d` | `GroupOp::Delete { recursive: false }`; non-empty needs a second `d` (confirm in status line) |
| `x` on a member row | `GroupOp::Remove` |
| `s` / `i` / `m` | `GroupOp::Send` / `Interrupt` / `Mail` -> OG5 plan -> confirm modal |
| `f` / `Enter` on a pane | `GroupOp::Focus` / focus pane and release keyboard (guide 6e2 convention) |
| `v` | `GroupOp::Reveal` |
| `e` | `GroupOp::Export { format }` (OG7) into a read-only viewer |

### 3.4 Drag a pane into a group

One pure rule, `group_drop_action(wm, source: DragSource, target: NodeRef) -> Option<Action>` in
`src/wm/group_view/drop.rs`, used by three drag sources:

1. a pane row inside the GROUPS tree (drag within the window);
2. a drawer window row (`src/wm/drawer/drag.rs` gains a `GroupNode` drop target only when the GROUPS window is open
   and the pointer is over it; the drawer's own rules are unchanged);
3. a window title-bar grip drag (`src/wm/window_drag.rs` gains `DropZoneKind::Group(NodeRef)` whose zones come from the
   GROUPS geometry `hit`).

Keyboard equivalent: `a` on a group node opens a pane picker (reuse the `:find` modal rows, `FindKind::Agent`);
colon `:group add <path> #<id>`. Mouse, key, colon, RPC (`group.add`) all reach `GroupOp::Add`.

### 3.5 Fan-out from the visualizer

The window builds the OG `FanoutPlan` by applying `GroupOp::Send { target, text, mode }` without `confirm`; the plan
comes back through `take_command_data` and opens the confirm modal (target list, per-target pre-check verdicts, expiry
countdown). `Enter` = `GroupOp::Confirm { plan_id }`, `Esc` = `GroupOp::Cancel`. The text is typed in a one-line input
in the detail pane, never pre-filled from terminal output. No `allow_echo_lock`, no `force`, cap and rate limit as OG5.

### 3.6 Status rollup and live update

- AV0: per-session rollup computed from `AgentState` of the session's panes (active session live; parked sessions from
  their `BackgroundSessionState` panes; saved-only sessions show `saved` without counts).
- AV2: OG3 `rollup.rs` per node. The window re-reads the model when the agent tracker's event `seq` moved (no polling of
  RPC from inside the process; the in-process ring is read directly). Badge order follows OG 4.1: `errored > blocked >
  done > working > idle > none`.

### 3.7 Ontology browser (read-only)

- Class data: DECISION 3. Recommended: the OG checker gains `--emit-index` which writes `ontology/index.json` (class IRI,
  label, parent, definition, tier, SKOS concept links), committed and regenerated by OG-side tooling; the binary embeds
  it with `include_str!` and parses with `serde_json`. No Turtle parser in Rust; no network; no file read at runtime.
- Instance view: for the selected live node, show the OG7 `jsonld` export (pretty, read-only, scrollable). Before OG7
  the instance view is hidden.
- Sanitise all text with `sanitize_display`; cap the index at 512 KiB (test).

### 3.8 Rendering, goldens and opt-in

- TUI: `src/ui/group_view_ui.rs`; GUI: `src/ui/group_view_gui.rs` (vector, like `traffic_monitor_gui.rs`).
- The window is closed by default and has no chrome when closed, so classic goldens do not change. Its own goldens live in
  `tests/snapshots/group_view__*.snap`, rendered under a fixed headless size and the Legacy key profile.
- Thin client: drawn host-side into the composed frame like every other side window; nothing in `src/attach` changes.

## 4. Surfaces (UNI-R01)

| Capability | Mouse | Keys | Colon | RPC / ctl | MCP | CLI |
|---|---|---|---|---|---|---|
| Open/close GROUPS | menu "View > Groups", title badges | toggle chord (DECISION 4; candidate `Ctrl+Alt+Y`, must be free in GUI and TUI per `keyconflict_data.rs`) + a leader key | `:groupview [toggle\|open\|close]` (alias `:groups`) | `groupview.toggle` via `wm.command`; `groupview.tree` (read) | `bilterm_agents_list` gains `view: "tree"` (read); toggles via `bilterm_colon_command` | `bilterm ctl groupview.tree` |
| Mode tree/graph/onto | tab chips | `Tab` | `:groupview mode tree\|graph\|onto` | `wm.command` | `bilterm_colon_command` | `bilterm ctl wm.command` |
| Select/expand | click, double-click | arrows, `Space`, `*` | `:groupview select <node>`, `expand`, `collapse` | `wm.command` | same | same |
| Add pane to group | drag (3 sources) | `a` + picker | `:group add <path> #<id>` (OG) | `group.add` (OG) | `bilterm_group` add (OG) | `bilterm group add` (OG) |
| New/rename/move/delete | context menu, drag group | `n` `r` `d`, drag via `m` then target `Enter` | `:group new\|rename\|move\|delete` (OG) | `group.*` (OG) | `bilterm_group` (OG) | `bilterm group ...` (OG) |
| Fan-out | chips + confirm modal | `s` `i` `m`, `Enter`/`Esc` in modal | `:group send\|interrupt\|mail`, `:group confirm <plan>` (OG) | `group.send\|...\|confirm` (OG) | `bilterm_group` (OG) | `bilterm group send --yes` (OG) |
| Ontology browse | click class | arrows, `o` | `:groupview onto [<class>]` | `groupview.onto` (read: class + children) | `bilterm_agents_list` `view: "onto"` | `bilterm ctl groupview.onto` |

MCP tool count stays 35 (asserted in `tests/api_error_paths.rs:589`, `tests/phase50_1_api.rs:177`,
`tests/phase51_1_api.rs:283`, `tests/v110_v120_v130_automation_api_mcp_playbooks.rs:119`); the OG plan's own
`bilterm_group` (35 -> 36) is OG's change, not this milestone's.

## 5. Files

New (all owned by this milestone, each under ~800 lines):

| File | Responsibility |
|---|---|
| `src/wm/group_view/mod.rs` | `GroupViewState` (active, focused, pinned, docked, rect, drag, mode, selection, expanded set, filter), accessors, `captures_input`. |
| `src/wm/group_view/model.rs` | `GroupViewModel`, `ViewNode`, rollup badges; AV0 builder from sessions; AV1+ builder from `GroupStore`. |
| `src/wm/group_view/op.rs` | `GroupViewOp`, `colon_form`, `apply` (exhaustive match). |
| `src/wm/group_view/geometry.rs` | `GroupViewLayout::compute`, `hit` -> `GroupViewHit` (single source for renderers and mouse). |
| `src/wm/group_view/graph_layout.rs` | Deterministic layered layout for graph mode. |
| `src/wm/group_view/drop.rs` | `group_drop_action` (3.4). |
| `src/wm/group_view/onto.rs` | Embedded ontology index, class tree (AV6). |
| `src/wm/group_view/json.rs` | `group_view_json`, `onto_json`. |
| `src/ui/group_view_ui.rs`, `src/ui/group_view_gui.rs` | TUI and GUI render. |
| `src/input/group_view_keys.rs`, `src/input/group_view_mouse.rs` | Key table; pure mouse planner + thin applier. |
| `src/colon_command/parse_group_view.rs` | `:groupview` grammar. |
| `src/api/rpc_group_view.rs` | `groupview.tree`, `groupview.onto`. |
| `tests/group_view_*.rs` | Parity, goldens, drag. |

Shared (edited, small hunks; see section 8): `src/action.rs`, `src/action_tests.rs`, `src/colon_command/parse.rs`,
`src/colon_command/execute_wm.rs`, `src/wm/mod.rs`, `src/wm/keyboard_focus.rs`, `src/wm/panel_dock.rs`,
`src/input/keymap_tables.rs`, `src/input/keyconflict_data.rs`, `src/input/modal.rs`, `src/input/mouse_wm.rs`,
`src/ui/mod.rs`, `src/ui/renderer.rs`, `src/api/rpc.rs` (`RPC_METHODS`), `src/api/rpc_dispatch.rs`, `src/api/mcp.rs`,
`src/pane/completion.rs`, `src/command_registry.rs`, `src/ui/help_catalog_data.rs`, `src/wm/drawer/drag.rs` (AV3),
`src/wm/window_drag.rs` (AV3), `docs/user-guide/11-navigator-sidebar-and-agent-traffic.md`.

## 6. Phases

Every phase: tests first; headless (`WindowManager::new_headless`); `scripts/verify.sh` PASS; ARCH-R04; parity test for
the surfaces it adds; no classic golden changes.

| Phase | Depends on | Scope | Files (new / shared) | Tests and exit criteria |
|---|---|---|---|---|
| **AV0** | none (runs now) | GROUPS window skeleton over existing data: implicit tree "session -> window" with per-session `AgentState` rollup; tree mode only; open/close/select/expand/focus; dock; `groupview.tree`; MCP `bilterm_agents_list view:"tree"`. | New: `src/wm/group_view/{mod,model,op,geometry,json}.rs`, `src/ui/group_view_{ui,gui}.rs`, `src/input/group_view_{keys,mouse}.rs`, `src/colon_command/parse_group_view.rs`, `src/api/rpc_group_view.rs`, `tests/group_view_surfaces.rs`. Shared: `action.rs` (+1 variant), `action_tests.rs`, `parse.rs` (+1 dispatch line), `execute_wm.rs` (+1 arm delegating to `group_view::op::apply`), `wm/mod.rs` (+1 field, +1 init), `keyboard_focus.rs` (+`GroupView`), `panel_dock.rs` (+`DockPanel::Groups`), `keymap_tables.rs`, `keyconflict_data.rs`, `rpc.rs`, `rpc_dispatch.rs`, `mcp.rs` (param only), `completion.rs`, `command_registry.rs`, `help_catalog_data.rs`, `ui/mod.rs` (+1 render call). | Round-trip `colon_form`; rollup per session table test; parity: key/colon/RPC/MCP reach the same `GroupViewOp`; goldens TUI + GUI renderer; classic goldens unchanged (`scripts/check_classic_goldens.sh`). |
| **AV1** | OG1 | Tree from `GroupStore`: grouping session root, groups, subgroups, static/dynamic members, stale `gone` rows with reason; `Root(path)`; filter. Read-only. | `group_view/model.rs`, `json.rs`, `ui` files. | Model built from an OG1 fixture with every stale reason; golden. |
| **AV2** | OG3 | Rollup badges from `rollup.rs`; live update on event seq; graph mode (`graph_layout.rs`); optional topology overlay from `agents_topology`. | `graph_layout.rs`, `model.rs`, `ui`/`gui`. | Badge order table; layout determinism (same input -> same rects); graph golden. |
| **AV3** | OG2 | Organize: new/rename/move/delete/remove via keys, menu and drag; `drop.rs` with three drag sources; pane picker. | `drop.rs`, `group_view_mouse.rs`; shared `src/wm/drawer/drag.rs`, `src/wm/window_drag.rs`, `src/input/mouse_wm.rs` (one hook line each). | Drop rule table (pane on group = Add, group on own descendant = refused, pane already member = no-op); drag plan tests for all three sources; parity with `:group add`. |
| **AV4** | OG5 | Fan-out chips, text input, confirm modal (`src/ui/fanout_confirm_ui.rs`, shared with OG6, section 8). | `op.rs`, new `src/ui/fanout_confirm_ui.rs`, `src/input/fanout_confirm_keys.rs`. | Plan shown before any write; `Esc` cancels; expiry; per-target refusals rendered; parity with `:group confirm`. |
| **AV5** | OG4 | Teams: role letters, lead marker, charter in detail pane, assign/unassign role via menu and `:team assign`. | `model.rs`, `ui` files. | Exactly-one-lead refusal surfaced; observer never offered as fan-out target. |
| **AV6** | OG0 merged (class view); OG7 (instance view) | Ontology browser: `onto` mode, embedded `ontology/index.json`, class tree, definitions; instance JSON-LD viewer. | `onto.rs`, `json.rs`; data `ontology/index.json` (generated by the OG checker). | Index parses; cap test; every class has a parent except roots; golden of the class tree. |

AV0 is the only phase that can run before any OG phase. AV1..AV6 each wait for the named OG phase to merge.

### AV0 as built (done)

- Window, ops, model, geometry, JSON, TUI render, GUI vector card (rollup bars; not yet wired as a texture, like the traffic card), keys, mouse planner, `:groupview`/`:groups`, RPC `groupview.tree`, MCP `bilterm_agents_list` `view: "tree"` (+ `root`, `depth`), dock (`DockPanel::Groups`), `KeyboardOwner::GroupView` (`:focus groups`).
- DECISION 4 resolved: no free global chord (Ctrl+Alt+Y is video, no free Ctrl+Alt letter, leader keyspace full), so the key is Window mode `G`; Window mode ends when it hands over the keyboard.
- Deviations: `NodeRef::Pane(session, id)` (window ids are only unique per session; `pane_key` resolves only in the active session); `#<id>` shorthand = active session; `Mode` accepts `tree` only; no panel scale (`PanelTarget::GroupView` is always 100); no `Filter`/`Root` (AV1); `[GROUPS]` is not in `:arrange`.
- Tests: `tests/group_view_surfaces.rs` (parity, rollup, mouse, RPC/MCP, TUI golden), colon round-trip in `parse_group_view.rs`.

## 7. Verification hosts

| Phase | Linux on a remote Linux build host | macOS GUI checks on a Mac | Windows on a VM |
|---|---|---|---|
| AV0 | verify.sh, goldens, parity | GUI renderer golden + one manual open/dock/close check | build + headless tests (keys only) |
| AV1, AV2 | verify.sh | graph mode GUI check | headless tests |
| AV3 | verify.sh, drag plan tests | drag from grip and drawer in the GUI | headless tests |
| AV4, AV5 | verify.sh (fan-out needs `--host-ptys` host tests, unix) | confirm modal GUI check | headless tests; fan-out refusal path |
| AV6 | verify.sh | GUI check | headless tests |

## 8. Collisions with other milestones and the OG plan

| Shared file | Other owner | Collision | Merge order / rule |
|---|---|---|---|
| `src/colon_command/execute_wm.rs` (1151 lines) | all milestones, OG1+ | Each new `Action` adds a dispatch arm; the file is 49 lines under the 1200 hard limit. | Each milestone adds at most one 3-line arm that delegates to its own module. If any PR would push it over 1180, that PR first moves the window-family arms into `src/colon_command/execute_windows.rs` (see index, shared prep). |
| `src/wm/mod.rs` (1154) | all milestones, OG1 | New state fields and init lines. | One field + one init line per milestone; group view state lives in `group_view/mod.rs`. Same 1180 rule. |
| `src/action.rs`, `src/action_tests.rs` | all milestones, OG | Enum variant additions conflict textually (same region), never semantically. | Rebase-only conflict; append variants in separate places (this milestone appends after `TrafficMonitor`). |
| `src/wm/keyboard_focus.rs` | tray (TR), quick terminal (QT), browser (BW) | Each adds a `KeyboardOwner` variant and extends `WINDOWS: [_; N]`; array length changes collide. | Merge order: QT1 -> TR1 -> BW1 -> AV0 for this file; each rebases and bumps `N`. |
| `src/wm/panel_dock.rs` | tray (TR) | Tray reserves a strip on the same edge the dock uses. | TR1 lands first and defines the tray strip; AV0 adds `DockPanel::Groups` after. |
| `src/input/keymap_tables.rs`, `keyconflict_data.rs` | QT, TR, BW | Chord choices. | Chords are fixed in the index (one table) before dispatch; each PR adds only its own rows. |
| `src/wm/drawer/drag.rs`, `src/wm/window_drag.rs` | research DW1/DW2, BW (pin drops) | New drop-target kinds. | AV3 after DW1; `DropZoneKind` additions are separate variants. |
| OG6 (drawer Groups section, AGENTS tree/hull, confirm modal, drag onto group) | OG plan | Duplicate tree view, drag rule and confirm modal. | DECISION 1: AV owns the tree/graph view, `drop.rs` and `fanout_confirm_ui.rs`; OG6 keeps the drawer Groups section and reuses `drop.rs` and the confirm modal. Order: OG5 -> AV4 -> OG6. If OG6 lands first, AV4 reuses its modal instead. |
| `src/api/rpc.rs` `RPC_METHODS`, `rpc_dispatch.rs`, `mcp.rs` | all | Table rows. | Rebase-only; MCP tool count unchanged by this milestone. |
| `src/pane/completion.rs` (1061) | all | Completion rows; file is high. | One row per milestone. |
| `ontology/` and `scripts/ontology-check.py` | OG plan | AV6 needs `--emit-index`. | OG-side change, requested from the OG owner; AV6 never edits the checker itself. |

## 9. Risks

| Risk | Mitigation |
|---|---|
| Visualizer becomes a second source of group truth | Window holds view state only; all mutations are OG `GroupOp`s. |
| Accidental fan-out by click | Chips only build a plan; the confirm modal is mandatory over `confirm_over`. |
| Large groups make the tree slow | Model rebuilt only when event `seq` or group store generation changes; cap rows at 2000 with a "more" row. |
| Graph layout instability breaks goldens | Deterministic layered layout; no physics. |
| Window clutter | Dockable; closed by default; Esc blurs. |
| Ontology data drift | `index.json` generated, never hand-edited; test checks its `ontologyVersion` matches the export's. |

## 10. Owner decisions

1. **Ownership split with OG6.** Recommended: this milestone owns the tree/graph view, the drag-to-group rule and the
   fan-out confirm modal; OG6 keeps the drawer Groups section and reuses them.
2. **Separate GROUPS window vs a tab in AGENT TRAFFIC.** Recommended: separate window (AGENT TRAFFIC is 785 lines and
   models edges, not containment).
3. **Ontology data source.** Recommended: generated `ontology/index.json` embedded at build time; no Turtle parser.
4. **Toggle chord.** Recommended: `Ctrl+Alt+Y` plus a leader key, if both are free in GUI and TUI (checked in AV0
   against `keyconflict_data.rs`); otherwise leader-only.
5. **AV0 ships before OG1.** Recommended yes: the session rollup tree is useful on its own and de-risks the window.
