# Handoff: swarm-of-swarms phase 1 (pick up on a machine with more disk)

Branch `feat/sos-host-links`, draft PR #298. Plan: [`swarm-of-swarms.md`](swarm-of-swarms.md).
Written 2026-12-11. Delete this file when the PR is ready for review.

## State

| Item | Status |
|---|---|
| Code for phase 1 (named remotes, `bilterm remote`, `rpc-proxy`, `src/hosts/`, `:hosts`, `hosts.*` RPC) | committed and pushed |
| `cargo check --lib --tests` | clean |
| `cargo test --lib` | **1486 passed, 0 failed, 3 ignored** (after the fixes in `4d9825cf`) |
| `scripts/verify.sh` full run | **never completed**: the build filled the disk (about 10 GiB of `target/` needed, 1 GiB was free). The `fail.txt` files seen were cargo link/copy errors from ENOSPC, not test failures |
| Integration tests (`tests/*.rs`), clippy, e2e | **not yet run on this branch** |
| Real ssh to a second machine | **not yet tried** |

The only real failures `verify.sh` ever reported on this branch were all fixed in `4d9825cf`
(async closure borrow in `src/hosts/link.rs`, `Action::Hosts` in `src/action_tests.rs`, `:hosts` missing from
`COLON_COMMANDS`, tab completion and the palette catalog).

## First steps on the new machine

```sh
git fetch && git checkout feat/sos-host-links
df -h .                      # need ~20 GiB free: the debug build of ~300 test binaries is ~10 GiB
scripts/verify.sh            # read the single output line; on FAIL read target/verify/<stage>/fail.txt then log
```

If a stage fails, fix only what its `fail.txt` names. Likely places for surprises, since only the lib
unit tests have run: integration tests that enumerate RPC methods or actions
(`tests/action_reachability.rs`, `tests/agent_guide.rs`, `tests/phase*_parity.rs`, `tests/*uniformity*`),
tests that assert the exact `--remote` argv (`tests/phase51_1_ssh_argv.rs`, `tests/thin_remote_e2e.rs`,
`tests/thin_client_e2e.rs`), and `tests/drawer_classic_parity.rs` (struct literal, already updated).
Also run `cargo clippy --all-targets` (the verify clippy stage).

## Manual acceptance (needs two machines, ssh keys, bilterm installed on both)

1. `bilterm remote add monster me@monster --bilterm-path ...` (path only if not on the usual dirs)
2. `bilterm remote check monster` shows `ok`
3. `bilterm --remote monster` attaches; `:quit` detaches, monster keeps running
4. In a running bilterm: `:hosts connect monster`, then `:hosts list` reaches `up`
5. `:hosts call monster workspace.status` returns the remote status
6. Drop the network: link shows `down` with ssh's message, returns to `up` by itself
7. `:hosts disconnect monster` leaves the remote untouched

## Design decisions and known limits

- Transport is ssh only, `BatchMode=yes` (keys or agent); nothing new listens on the network.
- `bilterm rpc-proxy` relays the host's JSON-RPC unix socket the same way `attach-proxy` relays the attach socket.
- Default remote command is `sh -c 'PATH=$PATH:~/.cargo/bin:...; exec bilterm ...'` as ONE ssh argument,
  so it works under sh/bash/zsh/fish/csh logins. `bilterm_path` (no shell characters) bypasses it.
- A reconnect never starts the remote host (`--no-start`), so `:quit --end` over there is respected.
- `hosts.call` blocks the single-threaded control plane up to 10 s (`MAX_CALL_WAIT`). Phase 3 makes it async.
- Links are not persisted across restarts (phase 2: `[hosts] autoconnect`). No UI beyond the status line yet.
- `:hosts` is distinct from the existing `:swarm` (worktree DAG inside one host) and `:remote`/`:ssh-tmux` (tmux links).
- `BILTERM_HOSTS_COMMAND` (argv template with `{dest}`) replaces the ssh command; unit tests use it with a fake remote script.

## Next work, in order

1. Get `verify.sh` to PASS, mark PR #298 ready for review.
2. Phase 2 (persist and show): `[hosts] autoconnect`, drawer tree with a host dimension, OIA `SOS n/m` segment.
3. Phase 3 (cross-host control): `--on NAME|@tag`, async `hosts.call` with tickets and fan-out.
4. A real `rpc-proxy` end-to-end test with the actual binary (model: `tests/attach_proxy_e2e.rs`). Not written yet.

## Disk note

This machine ran out of disk while building. `cargo clean` was run once (11.7 GiB freed) and the build
then refilled it. On a roomy machine nothing special is needed. To keep a small machine usable,
`CARGO_PROFILE_DEV_DEBUG=line-tables-only` shrinks `target/` a lot.
