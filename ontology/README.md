# bilterm ontology

A 4-tier realist ontology for bilterm, following the DarkOS 4-tier realist framework: BFO 2020 at the top, the
Common Core Ontologies (CCO) mid-level below it, the bilterm domain in tier 3, and graphs, schemas and taxonomies
bound to it in tier 4. It gives bilterm's runtime (daemons, sessions, panes, PTYs, agents, groups, teams) one shared
vocabulary for internal operations and for interoperability with other systems.

Design, operations, surfaces, phases and owner decisions: [`docs/plans/agent-groups-and-ontology.md`](../docs/plans/agent-groups-and-ontology.md).

Status: version 0.1.0, phase OG0 (data only; no Rust code reads these files yet).

## Tiers

```mermaid
flowchart TD
    subgraph T1["Tier 1: BFO 2020 (ISO/IEC 21838-2) - imported, not vendored"]
        E["Entity BFO_0000001"] --> C["Continuant"] & O["Occurrent"]
        C --> ME["Material entity BFO_0000040"] & SDC["Specifically dependent continuant"] & GDC["Generically dependent continuant"]
        SDC --> Q["Quality BFO_0000019"] & R["Role BFO_0000023"]
        O --> P["Process BFO_0000015"] & PB["Process boundary BFO_0000035"]
    end
    subgraph T2["Tier 2: CCO mid-level - imported, not vendored"]
        ART["Artifact / SoftwareSystem / InformationBearingArtifact"]
        AG["Agent / Person / AutonomousSoftwareAgent"]
        ICE["Directive / Descriptive / Designative ICE"]
        ACT["Act / AutomatedProcess / ProcessStep"]
        CQ["Quality / AgentRole"]
    end
    subgraph T3["Tier 3: bilterm domain - bilterm_domain.ttl, bilterm_domain.logic"]
        RT["Daemon, Workspace, Session, Window, Pane, PTY, Worktree, ChatBridge"]
        GR["AgentGroup, Team, AgentGroupingSession"]
        AI["AIAgent, HumanOperator"]
        RO["LeadRole, WorkerRole, ReviewerRole, ObserverRole"]
        ST["AgentActivityQuality (working, idle, blocked, errored, done), PaneProtectionQuality"]
        PR["TerminalProcess, ShellProcess, AgentProcess, AgentRun, AgentTurn, SwarmRun, StateTransition"]
        IC["Coordinate, PaneKey, MembershipSelector, Action, ColonCommand, FanoutPlan, TeamCharter, AgentEventRecord, AgentMailMessage"]
    end
    subgraph T4["Tier 4: bindings"]
        SK["bilterm_taxonomy.skos.ttl"]
        JS["schemas/*.schema.json + context.jsonld"]
        SH["shapes/*.shacl.ttl"]
        CY["bilterm_binding.cql"]
        EX["examples/*"]
    end
    T1 --> T2 --> T3 --> T4
    ME --> ART & AG & GR
    GDC --> ICE
    P --> ACT
    Q --> CQ
    R --> CQ
```

## Files

| File | Tier | Format | Content |
|---|---|---|---|
| `bilterm_domain.ttl` | 3 | OWL 2 / Turtle | 65 classes and their properties; each class has `rdfs:label` and `skos:definition` and subclasses a BFO or CCO class. Imports BFO and the CCO mid-level by IRI. |
| `bilterm_domain.logic` | 3 | OntoLogic DSL | The same classes, relations and the group/team axioms (acyclic containment, single parent, root grouping session, exactly one lead, non-empty membership). |
| `bilterm_taxonomy.skos.ttl` | 4 | SKOS | Concept scheme: hierarchy levels, group kinds, team roles, agent kinds (open list), agent states with rollup order, member forms, group operations. |
| `schemas/selector.schema.json` | 4 | JSON Schema 2020-12 | Membership selector (coord, agent_kind, agent_name, agent_state filter, group_ref). |
| `schemas/member.schema.json` | 4 | JSON Schema | Static member (pane_key + rebind hint + status) or selector. |
| `schemas/group.schema.json` | 4 | JSON Schema | Group node with subgroups, resolution and rollup; team rules apply when `kind = team`. |
| `schemas/team.schema.json` | 4 | JSON Schema | Team: charter, role assignments, exactly one lead. |
| `schemas/grouping-session.schema.json` | 4 | JSON Schema | Root wire/persistence document of one grouping session. |
| `context.jsonld` | 4 | JSON-LD 1.1 context | Maps the wire JSON onto ontology terms, so a wire document is also RDF. |
| `shapes/bilterm_groups.shacl.ttl` | 4 | SHACL (core + SPARQL) | Non-empty membership, single parent, acyclic containment, root grouping session, exactly one lead, charter, role scoping, pane key and path syntax. |
| `bilterm_binding.cql` | 4 | OpenCypher (Neo4j 5) | Constraints, class hierarchy nodes for tiers 1-3, label/relationship mapping, example load, consumer checks. |
| `examples/grouping-session.example.json` | 4 | JSON | Valid wire document (project group with a team subgroup, a stale static member, a group-ref selector). |
| `examples/grouping-session.example.ttl` | 4 | Turtle | The same session in realist RDF form (panes, PTYs, agents, qualities, roles); conforms to the shapes. |
| `examples/bad-*.json`, `examples/bad-*.ttl` | 4 | JSON / Turtle | Deliberately invalid; the checker requires them to fail. |

## IRIs

| Prefix | IRI | Notes |
|---|---|---|
| `bfo:` | `http://purl.obolibrary.org/obo/BFO_` | Imported ontology: `http://purl.obolibrary.org/obo/bfo.owl`. |
| `cco:` | `http://www.ontologyrepository.com/CommonCoreOntologies/` | Imported ontology: `http://www.ontologyrepository.com/CommonCoreOntologies/MidLevelOntology` (umbrella that imports the agent, artifact, information entity, event, quality and other modules). |
| `bilterm:` | `https://w3id.org/bilterm/onto#` | Ontology IRI `https://w3id.org/bilterm/onto`, version IRI `https://w3id.org/bilterm/onto/0.1.0`. The w3id redirect is not registered yet (plan decision 9). |
| `tax:` | `https://w3id.org/bilterm/onto/taxonomy#` | SKOS concepts. |
| `shapes:` | `https://w3id.org/bilterm/onto/shapes#` | SHACL shapes. |
| instances | `urn:bilterm:<host instance id>:<kind>:<id>` | Never dereferenceable; built from the random host instance id, so no host or user names leak. |

Every `bfo:` and `cco:` term used here is declared in the normative tier 1 and tier 2 files of the DarkOS 4-tier
realist framework; `scripts/ontology-check.py --normative DIR` verifies that. Terms used:

| Term | Label | Published CCO 2.0 equivalent |
|---|---|---|
| `bfo:0000040` | material entity | same IRI (BFO) |
| `bfo:0000035` | process boundary | same IRI (BFO) |
| `cco:Agent` (via `AutonomousSoftwareAgent`, `Person`) | agent | `https://www.commoncoreontologies.org/ont00001017` (confirmed) |
| `cco:Person` | person | `https://www.commoncoreontologies.org/ont00001262` (confirmed) |
| `cco:AutonomousSoftwareAgent` | autonomous software agent | none; framework extension, maps to Agent |
| `cco:InformationContentEntity` | information content entity | `https://www.commoncoreontologies.org/ont00000958` (confirmed) |
| `cco:DirectiveInformationContentEntity` | directive ICE | `https://www.commoncoreontologies.org/ont00000965` "Prescriptive Information Content Entity" (confirmed) |
| `cco:DescriptiveInformationContentEntity` | descriptive ICE | `https://www.commoncoreontologies.org/ont00000853` (confirmed) |
| `cco:DesignativeInformationContentEntity` | designative ICE | `https://www.commoncoreontologies.org/ont00000686` (confirmed) |
| `cco:InformationBearingArtifact` | information bearing artifact | `https://www.commoncoreontologies.org/ont00000253` "Information Bearing Entity" (confirmed) |
| `cco:Artifact`, `cco:SoftwareSystem`, `cco:Act`, `cco:AutomatedProcess`, `cco:ProcessStep`, `cco:Quality`, `cco:AgentRole` | - | not confirmed; mapping deferred (plan decision 14) |
| `cco:inheres_in`, `cco:has_quality`, `cco:agent_in` | relations | not confirmed; mapping deferred |

Notes on the normative snapshot:

- It uses the CCO 1.5 namespace with readable local names. Published CCO 2.0 uses opaque IRIs
  (`https://www.commoncoreontologies.org/ont000...`); the table above lists the equivalents confirmed against the
  published CCO 2.0 modules. An `owl:equivalentClass` bridge file is a later step (plan decision 14).
- Its relation IRIs for parthood and realization are malformed (`BFO_bfo_0000050` and similar), and it labels
  `BFO_0000038` as "temporal region" (in BFO 2020 that IRI is the one-dimensional temporal region; temporal region is
  `BFO_0000008`). This ontology uses none of those terms; it defines `bilterm:runtimePartOf` instead of BFO parthood.

## Realism in one paragraph

Running software things that occupy a host (daemon, workspace, session, window, pane, PTY) are artifacts, that is,
material entities: the configured portion of the computing device. What bilterm stores or sends about them (session
files, group specifications, actions, plans, charters) are information content entities, separate from the things.
Programs running in panes are processes; the agent driving such a program is a CCO agent. Team roles are BFO roles
borne by the agent (or pane) and scoped to one team. Agent states are qualities of the agent, and a state change is a
process boundary, recorded by a descriptive ICE (the agent event). Groups are aggregates of panes and agents, with a
specification ICE. Contested choices are listed in the plan, section 12, items 10-15.

## Validate

```sh
# Needs uv (https://docs.astral.sh/uv/); dependencies come from the script's inline metadata.
uv run scripts/ontology-check.py
# Add the BFO/CCO rooting check by pointing at a directory holding the tier 1 and tier 2 *.ttl files:
uv run scripts/ontology-check.py --normative <dir with bfo_2020.ttl and the CCO modules>
# Optionally lint the OntoLogic projection:
uv run scripts/ontology-check.py --ontologic <ontologic binary> --logic-lib <dir with bfo_2020.logic, cco_core.logic>
```

`BILTERM_ONTO_NORMATIVE=<dir>` works instead of `--normative`. The script prints one line per check and ends with
`PASS n/n` or `FAIL k/n`. It is not part of `scripts/verify.sh` (plan decision 7).

## Versioning

Semantic versioning on the ontology IRI: new terms bump the minor version; renaming or re-parenting a term bumps the
major version and keeps the old term with `owl:deprecated true` for one major version. JSON documents carry
`format_version` (wire format) and `ontology_version`; schema `$id`s include the version.
