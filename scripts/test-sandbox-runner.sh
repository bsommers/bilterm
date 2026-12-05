#!/usr/bin/env bash
# Cargo target runner (wired in .cargo/config.toml) that makes every test binary hermetic.
#
# Test binaries live in target/<profile>/deps/. For those, HOME and the XDG/Windows user dirs are
# pointed at a fresh temp tree, so in-process tests and every bilterm/shell process they spawn
# (which inherit the environment) write sessions, history, logs and shell history there instead of
# the developer's real ~/.local/state/bilterm. XDG_RUNTIME_DIR is private too, so tests never see
# (or signal) the daemons, sockets and agent mailboxes of a bilterm the developer has running.
# Anything else (`cargo run`, examples) is exec'd
# unchanged. scripts/verify.sh already sandboxes the whole run and exports BILTERM_TEST_SANDBOX,
# so the runner does not nest a second sandbox inside it.
set -u
case "$1" in
  */deps/*) ;;
  *) exec "$@" ;;
esac
if [ -n "${BILTERM_TEST_SANDBOX:-}" ]; then exec "$@"; fi

# rustup/cargo proxies spawned by tests must keep finding the real toolchain.
export CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}"
export RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}"

# Short root on purpose (same reasoning as verify.sh): long paths overflow sun_path and get
# clipped in rendered frames. The tree is tiny and removed when the binary exits.
if [ -d /tmp ] && [ -w /tmp ]; then base=/tmp; else base="${TMPDIR:-/tmp}"; fi
sandbox="$(mktemp -d "$base/btt.XXXXXX")" || exit 1
trap 'rm -rf "$sandbox"' EXIT

export BILTERM_TEST_SANDBOX="$sandbox"
export HOME="$sandbox/home" USERPROFILE="$sandbox/home"
export XDG_CONFIG_HOME="$sandbox/config" XDG_STATE_HOME="$sandbox/state"
export XDG_DATA_HOME="$sandbox/data" XDG_CACHE_HOME="$sandbox/cache"
export APPDATA="$sandbox/appdata/roaming" LOCALAPPDATA="$sandbox/appdata/local"
export XDG_RUNTIME_DIR="$sandbox/r"
mkdir -p "$XDG_RUNTIME_DIR" && chmod 700 "$XDG_RUNTIME_DIR"
mkdir -p "$HOME" "$XDG_CONFIG_HOME" "$XDG_STATE_HOME" "$XDG_DATA_HOME" "$XDG_CACHE_HOME" \
  "$APPDATA" "$LOCALAPPDATA"

"$@"
