//! Environment of the attach client whose input is being applied (thin-client PR 3). A background
//! host has none of the user's desktop variables (`DISPLAY`, `SSH_AUTH_SOCK`, ...), so while the
//! host applies one client's event, panes spawned by it get that client's allowlisted variables.
//! Thread-local and scoped by a guard: existing shells are never touched and panes spawned for any
//! other reason (RPC, timers, restore) get nothing extra.

use std::cell::RefCell;
use std::collections::BTreeMap;

thread_local! {
    static ACTIVE: RefCell<Option<BTreeMap<String, String>>> = const { RefCell::new(None) };
}

/// While alive, `inject_live_env` adds these variables (restores the previous scope on drop).
pub struct ClientEnvScope {
    prev: Option<BTreeMap<String, String>>,
}

impl ClientEnvScope {
    /// Enters a scope with `vars`; names are re-checked against the allowlist, others dropped.
    pub fn enter(vars: &[(String, String)]) -> Self {
        let map = vars
            .iter()
            .filter(|(k, v)| crate::attach::compose::env_name_allowed(k) && !v.chars().any(char::is_control))
            .cloned()
            .collect();
        Self { prev: ACTIVE.with(|a| a.replace(Some(map))) }
    }
}

impl Drop for ClientEnvScope {
    fn drop(&mut self) {
        ACTIVE.with(|a| *a.borrow_mut() = self.prev.take());
    }
}

/// Adds the active client's variables to a child's environment map (no-op outside a scope).
pub fn apply_active(env: &mut BTreeMap<String, String>) {
    ACTIVE.with(|a| {
        if let Some(m) = a.borrow().as_ref() {
            env.extend(m.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scope_applies_allowlisted_only_and_restores() {
        let mut env = BTreeMap::new();
        apply_active(&mut env);
        assert!(env.is_empty(), "no scope, no change");
        {
            let _s = ClientEnvScope::enter(&[("DISPLAY".into(), ":7".into()), ("PATH".into(), "/evil".into()), ("XDG_RUNTIME_DIR".into(), "/run/u".into())]);
            crate::pty::inject_live_env(&mut env, 3);
            assert_eq!(env.get("DISPLAY").map(String::as_str), Some(":7"));
            assert_eq!(env.get("XDG_RUNTIME_DIR").map(String::as_str), Some("/run/u"));
            assert!(!env.contains_key("PATH"), "non-allowlisted names are dropped");
            assert_eq!(env.get("BILTERM_PANE_ID").map(String::as_str), Some("3"));
        }
        let mut after = BTreeMap::new();
        crate::pty::inject_live_env(&mut after, 3);
        assert!(!after.contains_key("DISPLAY"), "scope ended");
    }
}
