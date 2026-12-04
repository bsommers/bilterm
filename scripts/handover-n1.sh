#!/usr/bin/env bash
# N-1 -> N live hand-over check (thin-client plan PR 12): builds a previous release of bilterm and
# runs tests/thin_live_upgrade_e2e.rs `a_real_previous_release_host_hands_over_to_this_build`
# against it: the old binary's thin client starts the old host `main`, then this build attaches
# with `--upgrade-host`; every shell must keep its PID and the client must reconnect.
#
#   scripts/handover-n1.sh [TAG]     TAG defaults to the newest v* tag reachable from HEAD
#
# The old release is extracted with `git archive` and built (debug) under
# $CARGO_TARGET_DIR/n1/<TAG> (default target/n1/<TAG>); a second run reuses the build. Unix only.
# Not part of scripts/verify.sh: it costs a second full compile.
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"
tag="${1:-$(git describe --tags --abbrev=0 --match 'v[0-9]*' HEAD)}"
git rev-parse -q --verify "refs/tags/$tag" >/dev/null || { echo "handover-n1: no tag $tag" >&2; exit 2; }
target="${CARGO_TARGET_DIR:-target}"
mkdir -p "$target/n1"
base="$(cd "$target/n1" && pwd)/$tag"
exe="$base/build/debug/bilterm"
if [ ! -x "$exe" ]; then
  rm -rf "$base/src"
  mkdir -p "$base/src"
  git archive "$tag" | tar -x -C "$base/src"
  (cd "$base/src" && CARGO_TARGET_DIR="$base/build" cargo build --bin bilterm)
fi
echo "handover-n1: old host $tag ($exe) -> this build"
BILTERM_N1_EXE="$exe" cargo test --test thin_live_upgrade_e2e a_real_previous_release_host_hands_over_to_this_build -- --nocapture
