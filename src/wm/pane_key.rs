//! Stable pane identity for chat-bridge replies (`pane_key`, chat bridge CB0, plan section 4.3).
//!
//! A coordinate (`d0:w1:main:y2`) contains the session name, which `session.rename` changes, and
//! a pane id can be reused after the pane closes. `pane_key` = `<instance>.<pane id>.<spawn
//! generation>`: the instance id is random per host process and the generation is the pane
//! object's process-unique spawn serial ([`crate::pane::CompositePane::spawn_generation`]). A key
//! resolves only while that exact pane object is alive in this process; a closed pane, a reused
//! id or a restarted host refuses instead of hitting the wrong pane.

use std::sync::OnceLock;

use crate::pane::PaneId;
use crate::wm::WindowManager;

/// Random id of this host process (16 lower-case hex chars), fixed for the process lifetime.
pub fn host_instance_id() -> &'static str {
    static ID: OnceLock<String> = OnceLock::new();
    ID.get_or_init(|| match crate::secure_fs::random_token_hex() {
        Ok(hex) if hex.len() >= 16 => hex[..16].to_string(),
        _ => {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos() as u64);
            format!("{:016x}", nanos ^ (u64::from(std::process::id()) << 32))
        }
    })
}

/// Formats a key for `id` / `generation` in this process.
pub fn format_pane_key(id: PaneId, generation: u64) -> String {
    format!("{}.{id}.{generation}", host_instance_id())
}

/// Splits `instance.id.generation`; `None` when malformed.
fn parse_pane_key(key: &str) -> Option<(&str, PaneId, u64)> {
    let mut it = key.trim().splitn(3, '.');
    let inst = it.next().filter(|s| !s.is_empty() && s.len() <= 32 && s.bytes().all(|b| b.is_ascii_hexdigit()))?;
    let id = it.next()?.parse::<PaneId>().ok()?;
    let generation = it.next()?.parse::<u64>().ok()?;
    Some((inst, id, generation))
}

impl WindowManager {
    /// `pane_key` of a live pane, `None` when `id` is not a pane of this workspace.
    pub fn pane_key(&self, id: PaneId) -> Option<String> {
        self.pane(id).map(|p| format_pane_key(id, p.spawn_generation()))
    }

    /// Resolves a `pane_key` to its pane id. Refuses (never guesses) when the key is malformed,
    /// belongs to another host process, the pane is gone, or the id now holds a different pane.
    pub fn resolve_pane_key(&self, key: &str) -> Result<PaneId, String> {
        let (inst, id, generation) = parse_pane_key(key).ok_or_else(|| "malformed pane_key (expected <instance>.<pane>.<generation>)".to_string())?;
        if inst != host_instance_id() {
            return Err("pane_key belongs to another host instance (host restarted?); re-resolve from pane.list".to_string());
        }
        let pane = self.pane(id).ok_or_else(|| format!("pane_key refers to pane #{id}, which is closed"))?;
        if pane.spawn_generation() != generation {
            return Err(format!("pane_key generation mismatch: pane #{id} was closed and its id reused"));
        }
        Ok(id)
    }

    /// True when this workspace's panes are host-owned PTYs (a `--headless --host-ptys` session
    /// host): they survive a GUI/client restart. Reported per pane as `host_ptys` (plan 4.3).
    pub fn pane_host_ptys(&self, id: PaneId) -> bool {
        self.is_host() && self.pane(id).is_some_and(|p| p.child_pid().is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_round_trips_and_refuses_reuse() {
        let mut wm = WindowManager::new_headless(24, 80);
        let id = wm.active_pane_id();
        let key = wm.pane_key(id).expect("live pane has a key");
        assert_eq!(wm.resolve_pane_key(&key), Ok(id));
        // Same id, new pane object: the old key must refuse.
        let fresh = crate::pane::CompositePane::new_headless(id, 24, 80);
        let gen_new = fresh.spawn_generation();
        wm.panes_mut().insert(id, fresh);
        let err = wm.resolve_pane_key(&key).unwrap_err();
        assert!(err.contains("generation mismatch"), "{err}");
        assert_eq!(wm.resolve_pane_key(&format_pane_key(id, gen_new)), Ok(id));
    }

    #[test]
    fn foreign_closed_and_malformed_keys_refuse() {
        let wm = WindowManager::new_headless(24, 80);
        let id = wm.active_pane_id();
        let generation = wm.pane(id).unwrap().spawn_generation();
        assert!(wm.resolve_pane_key(&format!("00000000000000ff.{id}.{generation}")).unwrap_err().contains("another host"));
        assert!(wm.resolve_pane_key(&format_pane_key(9999, 1)).unwrap_err().contains("closed"));
        for bad in ["", "x", "abc.1", "zz.1.2", "abc.p1.2", "abc.1.-2"] {
            assert!(wm.resolve_pane_key(bad).unwrap_err().contains("malformed"), "{bad}");
        }
    }

    #[test]
    fn headless_workspace_is_not_host_ptys() {
        let wm = WindowManager::new_headless(24, 80);
        assert!(!wm.pane_host_ptys(wm.active_pane_id()));
    }
}
