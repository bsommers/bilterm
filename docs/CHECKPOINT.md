---
status: COMPLETE
next: nothing pending in this worktree; for a cvm run go to `~/src/swe-skills-2` @ `5719e18` and supply task + budget + network
depends: [swe-skills-2]
---

# Checkpoint — restore review and cvm skill both landed — 2026-12-11

**Status:** COMPLETE
**Branch:** `fix/restore-review` @ `f5d0f0a` (docs checkpoint/handoff) atop `6b383fb` (trial 2). Matches `origin/fix/restore-review` when this file was written after the swe-skills push.
**Working Tree:** expect clean after committing this note update; source restore work is already in `6b383fb`.

## 1. Goal & Context

Restore review trials finished earlier. Follow-on was to wire cvm locators into `~/src/swe-skills-2` and leave a clear handoff. That skill commit is done.

## 2. Done (With Evidence)

- Restore trial 1: `f6a1f44`. Trial 2: `6b383fb`. Report `/datanapps/restore-trial/review/fix-report.md` has `DONE` / `DONE2`. Verify was `PASS 272/272`.
- Session docs commit: `f5d0f0a` on `fix/restore-review`, pushed.
- swe-skills-2: `5719e18` (`docs(cvm): wire registry/build-tooling locators into running-agents-in-cvm`) on `feat/wire-wip-skills`, pushed. Locators verified.

## 3. Failed / Blocked (With Root Cause)

- None open for restore or the skill commit. A cvm run is blocked only by missing user task/budget/network (by design).

## 4. State That May Have Changed

- `CARGO_TARGET_DIR=/datanapps/cargo-target/bilterm-r7`. Do not use `/tmp`.
- `~/src/ai/projects/cvm` still has unrelated dirty files. Leave them alone.

## 5. Explicit Authorizations & Scope

- Bilterm restore: do not re-open trials; no further push/PR unless asked.
- swe-skills cvm skill: committed and pushed under "commit and push" + "continue autonomously".
- No paid cvm run without a named task, budget, and network policy.

## 6. Next Steps (Exact Commands In Order)

1. `git -C /datanapps/worktrees/bilterm-restore-r7 status -sb` — expect `fix/restore-review` clean (or only this session-note update).
2. `git -C ~/src/swe-skills-2 status -sb` — expect `5719e18` with only the two untracked unwired skill dirs.
3. Stop. Next actionable work needs a user-named cvm task.
