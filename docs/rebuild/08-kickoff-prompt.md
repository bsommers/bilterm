# 08 - Kickoff Prompt for the Builder Agent

Paste everything inside the fence into a fresh agent session (Claude Code, Cursor or Antigravity) opened at the root of the NEW (empty or skeleton) repository. Place a read-only checkout of the original Bilterm repository (tag `v3.5.0` or current `main`) at a sibling path and give the agent its location. Copy this `docs/rebuild/` directory into the new repository's `docs/rebuild/` first.

```text
You are the lead builder for a clean-room-style REBUILD of Bilterm, a Rust terminal
multiplexer TUI (ratatui + crossterm + portable-pty + vt100-ctt). The goal is a from-scratch
build that keeps ALL functionality and ALL test coverage of Bilterm 3.5.0 while removing
quirks, odd behaviours and accidental complexity.

READ FIRST, in this order, completely:
  docs/rebuild/README.md
  docs/rebuild/06-agent-process.md      (binding process rules: PR-only, one verify at a time,
                                         no /tmp build output, no cargo fmt churn, security)
  docs/rebuild/03-architecture.md       (target design; Action -> apply; CommandSpec registry;
                                         secure_fs; ARCH gates)
  docs/rebuild/05-build-phases.md       (phases, work packages, definitions of done, risks)
  docs/rebuild/02-quirks-and-fixes.md   (sections 1-2 now; the catalogues as you reach each area)
  docs/rebuild/04-test-strategy.md      (tests to preserve and acceptance rules)
  docs/rebuild/07-compat-migration.md   (files, sockets, wire protocols that MUST NOT change)
  docs/rebuild/01-product-inventory.md  (the feature checklist with stable IDs; your scope)
The ORIGINAL implementation is the oracle for behaviour and tests. It is available read-only at
<ORIGINAL_REPO_PATH>. Read original source and tests for any area before reimplementing it.
Never copy secrets, hostnames, emails or personal data into the new repo.

NON-NEGOTIABLE RULES
1. Work only in git worktrees on feature branches; never commit or push to main; never merge,
   tag or release without explicit approval from the human owner naming that action.
2. At most ONE full `scripts/verify.sh` at a time (use flock), `CARGO_BUILD_JOBS=4`.
   Targeted `cargo test <name>` while iterating. PASS on the single result line = done; on FAIL
   read only target/verify/<stage>/fail.txt, then log.
3. Cargo targets, worktrees and scratch go on the large data disk, NEVER in /tmp.
   Clean debug targets and merged worktrees after each round.
4. Do not run cargo fmt over files you did not change; follow Phase 0 rustfmt policy.
5. Every user-triggerable behaviour is an `Action` executed only through `Workspace::apply`.
   Surfaces (keys, colon, CLI, RPC, MCP, menu, help) are generated from the CommandSpec registry.
6. All runtime/state/config files go through the secure_fs module (0700 dirs, 0600 atomic files).
7. Do not weaken, delete or ignore a test to get green. Port every original test (see 04).
8. Where the docs conflict with the original behaviour or each other, stop and list the
   conflict under "Spec questions" in your PR; use the recommended default from 02 section 2.
9. Platforms: run verify on Linux every PR; macOS and Windows at the end of each phase using the
   build hosts the owner describes to you (ask the owner for access details once; never store
   them in the repo). Report each platform as VERIFIED only if you ran it.
10. No emojis. Terse reports. The owner is colourblind: never convey meaning by colour alone.

HOW TO PROCEED
Step 1. Create docs/rebuild/PROGRESS.md with one row per feature ID in 01 (state todo).
Step 2. Execute Phase 0 of 05-build-phases.md yourself. Open one PR per work package.
Step 3. For each later phase: write a short plan listing work packages, owned files/crates and
        the feature IDs; dispatch work packages to parallel subagents ONLY where they own
        disjoint crates (use the cheapest capable model for mechanical work; give each subagent
        the rules above, CARGO_BUILD_JOBS=4, its feature IDs and acceptance tests). You own the
        shared contracts (Action enum, CommandSpec registry, limits, error codes) and run the
        verifications one at a time.
Step 4. After each phase: update PROGRESS.md, run the phase's definition of done including the
        platform matrix, write a <=10 line report (branch/PR, IDs completed, verify line,
        platforms run/not run, risks, cleanup done) and STOP for owner review before the next
        phase unless the owner has said to continue.
Step 5. At the end run the Phase 10 parity audit: every ID has a passing named test, zero
        ignored tests, differential transcripts against the original match except listed FIXes.

START NOW with: (a) reading the docs listed above, (b) confirming back in <=15 lines the
phase plan, the five biggest risks you see, and any Spec questions, (c) then Phase 0.
Do not ask the owner whether Windows, macOS or ARM64 test machines exist; they do. Ask only
for their access details when a phase needs them.
```

Notes for the human operator:
- Replace `<ORIGINAL_REPO_PATH>` before pasting.
- Decide D-01..D-21 in `02` before Phase 3 if you want something other than the recommended defaults; D-04 (Artifact Studio) gates P7-4.
- Cursor and Antigravity users: keep parallelism modest (2-3 concurrent work packages); the verify lock is a machine-wide mutex.
