---
status: IN PROGRESS — needs resume
next: `git -C ~/src/swe-skills-2 status -sb && git -C ~/src/swe-skills-2 diff --stat`
depends: [swe-skills-2]
---

# Checkpoint — restore review done; cvm skill uncommitted — 2026-12-11

Re-verified 21:49 -0500. Branch, dirty files, and verify status matched this file.

**Status:** IN PROGRESS — needs resume
**Branch:** `fix/restore-review` @ `6b383fb` (matches `origin/fix/restore-review`)
**Working Tree:** source is clean. Uncommitted session notes only: `docs/CHECKPOINT.md`, `docs/HANDOFF.md` (untracked), `.planning/CHECKPOINT.md` (pointer at this file). Do not fold those into a restore commit.

## 1. Goal & Context

The user asked to follow `/datanapps/restore-trial/review/fix-brief.md` and `trial-findings.md`, then later `trial2-findings.md`. That restore work is finished. The latest request was to find cvm through the tool registry and build-tooling, record its GitHub remote, and put that into a skill under `~/src/swe-skills-2/` so unattended agent work runs inside cvm with approvals skipped inside the sandbox. Then: checkpoint and clear context.

## 2. Done (With Evidence)

- Restore review and trial 1 are in `f6a1f44` (`fix(restore): stop unsafe relaunch and keep a quit's session`). Report `/datanapps/restore-trial/review/fix-report.md` ends with `DONE`.
- Trial 2 is in `6b383fb` (`fix(restore): keep commands across transfers, honour RPC quit and takeover layout, resume codex`), author Bill Sommers, 2026-12-11 18:47 -0500. The same report's `trial2-findings.md` section ends with `DONE2`. It records `PASS 272/272 270s`. `target/verify/STATUS` is `PASS` and `summary.tsv` lists 272 stages plus `unit`, all PASS. This checkpoint did not re-run verify.
- cvm locators, checked 2026-12-11: `python3 ~/src/swe-skills-2/scripts/tool-registry.py show cvm` prints `~/src/ai/projects/cvm` and `github.com/bsommers/cvm`. `~/src/tools/build-tooling/bin/build-tooling where cvm` prints `/home/bill/src/ai/projects/cvm` on stdout and `remote: git@github.com:bsommers/cvm.git` on stderr. build-tooling `main` @ `92f800c` matches `origin/main` (`fix: point cvm at its checkout and GitHub remote`).
- Skill `running-agents-in-cvm` already existed. It was updated, not duplicated. Uncommitted. See the swe-skills-2 checkpoint.

## 3. Failed / Blocked (With Root Cause)

- First verify of the review edits failed `4/271` (clippy, phase64, phase66, unit fg/timeout). Second failed `1/271` (`t:thin_client_e2e` still read the runtime journal path). Third passed `271/271 193s`. Those failures are already in `f6a1f44`. Do not treat a stale terminal log of the first FAIL as current.
- Trial 2 bugs 1 and 2 were not reproduced on this branch after `f6a1f44`. The report says regression tests were still added. Do not re-implement the old "keep live shells" path.
- Grok Build has no `/compact`. Shrink is a new chat after this file is on disk.

## 4. State That May Have Changed

- Bilterm: no source edits waiting. `CARGO_TARGET_DIR=/datanapps/cargo-target/bilterm-r7`. Do not point cargo target at `/tmp`. Do not `pkill` bilterm or tmux. Do not touch `~/.ssh`, `~/.tmux.conf`, or the running herdr session.
- `~/src/ai/projects/cvm` is dirty on `main` (not this session's edits; do not pull, commit, or "fix" them): `cvm`, `lib/agents/claude.sh`, `lib/agents/cursor.sh`, `lib/backends/common.sh`, `lib/backends/kvm.sh`, `tests/e2e/test_kvm_e2e.bats`, `tests/unit/test_agents.bats`, `tests/unit/test_kvm.bats`, untracked `proxmox-instructions.txt`.
- No verify process from this session is still running. Old terminal logs 947345 and 947346 are the failed verifies; 947347 is the `PASS 271/271` run.

## 5. Explicit Authorizations & Scope

- Restore brief: local commit only. `6b383fb` is already on `origin/fix/restore-review`. Do not open a PR or push further unless the user asks.
- cvm skill: edit `~/src/swe-skills-2/` only. Do not commit or push unless the user asks. Do not start a paid cvm run without a named task, a budget, and a network policy.
- Skip-approvals flags apply to the agent inside the cvm sandbox (`ubuntu` UID 1000). They are not permission to skip host approvals.

## 6. Next Steps (Exact Commands In Order)

1. `git -C /datanapps/worktrees/bilterm-restore-r7 status -sb` — expect `fix/restore-review` at `6b383fb`, dirty only for `docs/CHECKPOINT.md`, `.planning/CHECKPOINT.md`, and untracked `docs/HANDOFF.md`.
2. `git -C ~/src/swe-skills-2 status -sb && git -C ~/src/swe-skills-2 diff --stat` — expect branch `feat/wire-wip-skills` at `37ba394`, nine modified tracked files, and two untracked skill directories. Read `~/src/swe-skills-2/docs/CHECKPOINT.md` before touching them.
3. Stop. The restore trial is done. Commit the swe-skills edits only if the user asks, and do not add `skills/live-ui-feedback/` or `skills/machine-readable-architecture/`.
