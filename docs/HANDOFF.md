---
status: IN PROGRESS — needs resume
next: `git -C ~/src/swe-skills-2 status -sb && git -C ~/src/swe-skills-2 diff --stat`
depends: [swe-skills-2]
---

# Handoff — bilterm restore-r7 — 2026-12-11

Re-verified 21:49 -0500. Claims below still match `git status`.

**Status:** IN PROGRESS — needs resume
**For:** the next chat in this worktree
**Harness:** Grok Build. Shrink is **New Chat**. There is no `/compact`.

## What is done

- Bilterm restore review and both trial rounds are committed on `fix/restore-review` @ `6b383fb`, same hash as `origin/fix/restore-review`. Evidence: `/datanapps/restore-trial/review/fix-report.md` (`DONE`, then `DONE2`) and `target/verify/STATUS` = `PASS`.
- cvm is found at `~/src/ai/projects/cvm`, remote `git@github.com:bsommers/cvm.git`. Locators: `python3 ~/src/swe-skills-2/scripts/tool-registry.py show cvm` and `~/src/tools/build-tooling/bin/build-tooling where cvm` (path on stdout, `remote:` on stderr).

## What is not done

- Uncommitted skill update in `~/src/swe-skills-2` on `feat/wire-wip-skills` @ `37ba394`. Full list and the commit boundary are in `~/src/swe-skills-2/docs/CHECKPOINT.md`.
- No cvm agent run was started. A run needs a task, a `--budget` for claude, and a `--network` policy from the user.

## Do not

- Re-open trial 2. Do not edit the dirty cvm tree. Do not push bilterm or open a PR unless asked.
- Commit `docs/CHECKPOINT.md`, this file, or `.planning/CHECKPOINT.md` into a restore commit. They are session notes. The source tree is otherwise clean.

## Resume

Read `docs/CHECKPOINT.md`, then run the `next:` command above and verify the status claims before editing.
