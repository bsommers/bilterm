# Bilterm Rebuild Specification

A complete, self-contained plan for rebuilding Bilterm (Rust TUI terminal multiplexer, snapshot 3.5.0, `origin/main` at merge of PR #199) from scratch with an AI coding agent, keeping all functionality and test coverage while removing quirks and accidental complexity. Generated from the 3.5.0 source tree (611 `src` files, 182,206 lines; 241 test files, 79,489 lines; about 3,600 tests), its 193 PRs, 6 issues, CHANGELOG, lessons-learned docs and recorded owner decisions.

| File | Contents |
|---|---|
| `01-product-inventory.md` | Product definition and the exhaustive feature checklist with stable IDs (about 2,000 items) |
| `02-quirks-and-fixes.md` | Classes, owner decisions D-01..D-21 with defaults, lessons learned, ~150 history-derived quirks, ~200 area-local quirks, version history |
| `03-architecture.md` | Target crate layout, process/thread model, Action -> apply, CommandSpec registry (uniform surfaces), platform traits, config, security, ARCH gates |
| `04-test-strategy.md` | Strategy, acceptance tests per ID, platform matrix, then the full inventory of the original suite, verify.sh gate, harness, flaky catalogue, budgets |
| `05-build-phases.md` | Phases 0-10, work packages with sizes and dependencies, milestones, differential testing, risk register |
| `06-agent-process.md` | Binding process rules for the builder agent (PR-only, one verify at a time, storage, security, platforms) |
| `07-compat-migration.md` | Files, paths, sockets, wire protocol constants, env vars, release assets that must stay compatible |
| `08-kickoff-prompt.md` | Ready-to-paste prompt for the builder agent |

## Reading order
Human: README, 02 section 2 (decisions), 05. Builder agent: as listed in `08`.

## Conventions
- IDs: `<PREFIX>-NNN` (features), `Q-NNN` (quirks), `D-NN` (owner decisions), `R-NN` (risks), `WP` = `P<phase>-<n>`.
- Source paths in inventory lines refer to the ORIGINAL 3.5.0 tree.
- Classes: COMPAT (keep), FIX (build the clean behaviour), DECISION (owner chooses; default given).
- Known spec limitations: fragments were produced by area-specific source reads; some `tests:` fields say NONE where a test may exist under another name (verify while porting); the in-TUI `:mcp` console, the colon-command and key-chord tables are expanded in Part B2 of `01`; Artifact Studio (PR #180) is unmerged and documented from its diff only.
- Not committed: these files are working documents; the owner decides when to commit them (PR-only workflow).
