# 06 - Builder Agent Process Rules

Audience: the AI coding agent (Claude Code, Cursor, Antigravity or similar) doing the rebuild. These rules come from the project owner's recorded preferences and from incidents in the existing project's history (disk exhaustion, runaway verifies, direct pushes to main, flaky tests). Obey them literally. Where a rule says "owner approval", stop and ask; do not infer approval from silence or from a previous approval for a different action.

## 1. Authority and approvals

| Action | Allowed without asking | Needs explicit owner approval |
|---|---|---|
| Edit files in your own worktree/branch | yes | |
| Commit on a feature branch | yes (only when the kickoff prompt or phase doc says to commit) | |
| Push a feature branch, open a PR | yes once local verify is PASS | |
| Merge a PR | never | always, per PR, by name/number |
| Push to `main`, force-push `main`, tag, publish a release/pre-release | never | always |
| Delete remote branches, close issues | never | always |
| Install system packages, change global git/shell config, `sudo` | never | always |
| Anything outward-facing (posting comments to other people's PRs, emailing, uploading assets) | never | always |
| Start/stop VMs on the build hosts, run builds there | yes when a phase says so | |

Approval for one PR does not extend to another. "Deal with it" or "look at it" is not "merge it".

## 2. Git workflow (PR only)

1. Never commit to or push `main`. Even where the hosting platform lets an admin bypass branch protection, do not use that. A past direct admin-bypass push is the reason for this rule.
2. One work package = one branch = one PR. Branch names: `feat/<area>-<slug>`, `fix/<slug>`, `docs/<slug>`, `chore/<slug>`, `refactor/<slug>`.
3. Create worktrees with `scripts/worktree.sh new <name> [branch]` (the rebuild repo must carry an equivalent script; see 03-architecture section 11). Never do a rebuild phase inside the main checkout.
4. Commit messages: Conventional Commits (`feat(area): ...`, `fix(...)`, `refactor(...)`, `test(...)`, `docs(...)`, `chore(...)`), subject <= 72 chars, body explains why. End with the attribution trailer your harness mandates (for Claude: `Co-Authored-By: <model> <noreply@anthropic.com>`).
5. PR description: what/why, feature IDs touched (for example `KEY-004, CMD-012`), the single-line verify result, platform runs performed (and which were NOT run), and any quirk IDs resolved from `02-quirks-and-fixes.md`. Draft the PR for human review; do not self-merge.
6. Keep PRs reviewable: target < 1500 changed lines excluding generated snapshots and moved code. Moves and behaviour changes go in separate commits.
7. Rebase onto latest `origin/main` before opening a PR; resolve conflicts yourself. If you push a rebased branch use `--force-with-lease` on your own feature branch only.
8. Do not use `git add -A` blindly; stage by path. Never commit `.env`, credentials, tokens, `target/`, `bilterm.log`, or local checkpoint files.
9. Local CI first. The owner wants hosted CI minimised: do NOT push commits just to see whether CI passes, do not re-run hosted workflows, do not spam `gh pr update-branch`. Gate with `scripts/verify.sh` (and `scripts/ci-local.sh` if present) locally. Hosted matrix runs are `workflow_dispatch` only, by hand, for platform-sensitive changes or when asked.

## 3. One verification at a time

- At most ONE `scripts/verify.sh` full run on the machine at any moment. Concurrent full builds saturated the NVMe write cache on the reference machine (load average ~180, an hour of stalls). Use a lock: `flock <lockfile> scripts/verify.sh` (the lock path is machine-local, e.g. `/datanapps/claude-tmp/verify.lock`; put it outside the repo).
- Always set `CARGO_BUILD_JOBS=4` (or lower) in agent runs, including subagents.
- While iterating, run only targeted commands: `cargo check`, `cargo test <name>`, `scripts/verify.sh --only <stage>`, `scripts/verify.sh --quick`. Run the full `scripts/verify.sh` once, at the end of a work package.
- Read the result via the single-line contract: PASS means done. On FAIL read only `target/verify/<stage>/fail.txt`, then `target/verify/<stage>/log` if still unclear. Do not paste whole logs into context.
- Parallel work packages are fine, but verification is serialised by the coordinator.

## 4. Storage and build artifacts

- `/tmp` is often a RAM-backed tmpfs with a quota; a single debug test build is ~9 GB with line-table-only debug info (19 GB with full debug) and has filled it, causing zero-byte logs that look like test failures.
- NEVER put cargo targets, venvs, node_modules, VM images or other large output in `/tmp`. Use a roomy disk: worktrees under `<data>/worktrees/`, cargo targets under `<data>/cargo-target/<name>` via `CARGO_TARGET_DIR`. `scripts/worktree.sh` reads `BILTERM_WORKTREE_ROOT`/`BILTERM_TARGET_ROOT` or `git config bilterm.worktreeRoot|targetRoot`.
- Scratch files: the harness scratchpad dir, not `/tmp`. Tests must use `tempfile` under the verify script's isolated short TMPDIR.
- After each test round and after each release: delete debug targets and merged worktrees you created (`git worktree remove`, `rm -rf <data>/cargo-target/<name>/debug`), never ones in use by a running agent, never the installed binary. Include "cleanup done" in your end-of-round report.
- Check `df -h` on the data disk before starting a build; if free space < 40 GB, clean before proceeding.

## 5. Formatting and lint

- Do NOT run `cargo fmt` over the tree (or anything that reformats files you did not change). The reference repo has legacy drift and a whole-tree fmt creates unreviewable churn. The rebuild starts clean, so the rule changes to: commit a `rustfmt.toml` in Phase 0, run `cargo fmt` only in the PR that introduces it, and thereafter keep fmt clean with `scripts/verify.sh --fmt`. Until Phase 0 lands, apply no formatting tools.
- `cargo clippy --all-targets -- -D warnings` must pass. Suppressions need an inline `#[allow(...)]` with a one-line justification.
- No `unwrap()`/`expect()` in non-test code paths reachable from untrusted input (PTY output, RPC, files, clipboard, network). Tests may unwrap.

## 6. Security constraints (always on)

1. All runtime directories and files go through `secure_fs` (dirs 0700, files 0600, atomic writes, `validate_safe_name`). No direct `std::fs::write` into state/runtime/config dirs.
2. Untrusted input is bounded: every size/count that comes from a PTY escape sequence, image header, RPC argument, clipboard or file must have a documented cap and a test for the cap.
3. Secrets (tokens, keys) are generated from the OS CSPRNG, never logged, redacted in logs/inspector/RPC output, compared in constant time where practical.
4. RPC/MCP write-capable operations are gated by explicit config (`allow_*` flags, default off) and path-confined; see 03-architecture section 9.
5. Any embedded HTTP server binds loopback only, uses a random per-run token and a strict CSP.
6. Child processes are spawned without a shell where possible; arguments are never concatenated into a shell string from untrusted data.
7. Never put the owner's email, real name, host names of private machines, SSH key paths or credentials in code, docs, tests, commit messages, PR bodies or logs. Use generic terms ("Mac build host", "Linux Windows-x64 VM").
8. Do not transmit project or user details to outside services.

## 7. Subagent usage (if your harness supports it)

- Plan and research subagents: cheapest capable model. Mechanical edits, lint fixes, boilerplate: smallest model. Multi-file integration/debugging/review: mid-tier. Reserve the top tier for hard architecture or high-risk security review.
- Subagents must receive: goal, owned files (disjoint from other agents), the feature IDs, the acceptance tests, the process rules in this file, and `CARGO_BUILD_JOBS=4`.
- The coordinator alone owns shared wiring points (`Action` enum, `apply()` dispatch, command registry, keymap registry, RPC method registry) to avoid merge conflicts. Work packages that need a new Action add it in a tiny preliminary PR.
- Subagent output must be terse: status, files changed, verify line, open risks.

## 8. Platform build and test machines (high level)

All of these are available to the maintainer; do not ask whether they exist. Plan real runs on them and mark results VERIFIED only if you actually ran them.

| Platform | Where | Procedure |
|---|---|---|
| Linux x86_64 (gnu and musl), aarch64 musl | the Linux workstation | `scripts/verify.sh`; release: `scripts/build-release-assets.sh <tag> [--dos]` |
| Windows x64 | a libvirt/KVM Windows 11 VM on the Linux workstation | `scripts/build-windows-vm.sh <tag> --arch x64 --test` (the VM helper dir is passed via `WIN_DEVVM_DIR`) |
| macOS arm64 and Intel x86_64 | an Apple Silicon Mac reachable over SSH (both rust targets installed; Intel via Rosetta) | use a git worktree on the Mac, never its main checkout; non-interactive shells need `/usr/local/bin:/opt/homebrew/bin` appended to PATH |
| Windows ARM64 (native) | a Parallels Windows 11 ARM64 VM on that Mac | `scripts/build-windows-vm.sh <tag> --arch arm64 --test` run on the Mac; the local tag must exist and is never pushed |
| BSD (OpenBSD/FreeBSD) | no VM yet | state "not verified on BSD"; do not claim support |

Rules: ask the owner for the exact host names/keys when a phase needs them; they are intentionally not in this repository. If a build host is unreachable, say so in the PR and mark the platform UNVERIFIED rather than blocking; the owner may need to restart the machine. Each phase's definition of done lists which platforms must have been run.

## 9. Communication and reporting

- End-of-task report: <= 10 lines: branch, PR URL, feature IDs completed, single-line verify result, platforms run / not run, follow-ups, cleanup done. No emojis.
- Record durable decisions as ADRs in `docs/architecture/adr/NNNN-title.md` in the same PR.
- When a quirk fix changes user-visible behaviour, add a CHANGELOG entry (Keep a Changelog format) and a migration note in `docs/rebuild/07-compat-migration.md` terms (alias kept? deprecation window?).
- If you discover a spec gap or contradiction, do not silently choose: add it to the PR description under "Spec questions" and pick the recommended default from `02-quirks-and-fixes.md` section 4.
- The owner is colourblind: never convey meaning by colour alone in UI, docs or diagrams; always pair with text/symbol/position. Offer high-contrast themes.
- Use they/them for the owner if you must refer to them; keep references minimal.

## 10. Stop conditions

Stop and ask when: a verify stage fails twice for the same unexplained reason; a required approval is missing; a test must be deleted, weakened or `#[ignore]`d to pass (never do this silently: each ignore needs a tracked reason in `skips.txt` policy); disk < 20 GB free; a platform host is down; the spec and the original behaviour conflict.
