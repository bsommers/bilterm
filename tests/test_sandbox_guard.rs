//! Guard: test binaries must never see the developer's real HOME / XDG state dirs.
//!
//! `.cargo/config.toml` routes every test binary through `scripts/test-sandbox-runner.sh` (and
//! `scripts/verify.sh` sandboxes its whole run); both export `BILTERM_TEST_SANDBOX` and point
//! HOME and XDG_* inside it. Without that, ~30 test binaries wrote sessions (including
//! `sessions/default.toml`), history and logs into the real `~/.local/state/bilterm`.
//! If this fails, the runner wiring was removed or bypassed: restore it rather than
//! deleting this test.
#![cfg(unix)]

use std::path::{Path, PathBuf};

fn sandbox() -> PathBuf {
    let dir = std::env::var_os("BILTERM_TEST_SANDBOX").map(PathBuf::from).expect(
        "BILTERM_TEST_SANDBOX unset: test binaries must run through scripts/test-sandbox-runner.sh \
         (.cargo/config.toml) or scripts/verify.sh so they cannot write the real ~/.local/state/bilterm",
    );
    assert!(dir.is_dir(), "BILTERM_TEST_SANDBOX {} is not a directory", dir.display());
    dir
}

fn assert_inside(what: &str, path: &Path, root: &Path) {
    assert!(path.starts_with(root), "{what} = {} escapes the test sandbox {}", path.display(), root.display());
}

#[test]
fn user_dirs_point_into_the_test_sandbox() {
    let root = sandbox();
    for var in ["HOME", "XDG_STATE_HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME"] {
        let val = std::env::var_os(var).unwrap_or_else(|| panic!("{var} unset inside the test sandbox"));
        assert_inside(var, Path::new(&val), &root);
    }
}

#[test]
fn state_dir_resolvers_land_in_the_test_sandbox() {
    let root = sandbox();
    assert_inside("history dir", &bilterm::pane::history_store::default_history_dir(None), &root);
    assert_inside("log dir", &bilterm::launcher::resolve_log_directory(), &root);
}
