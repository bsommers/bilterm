//! Version skew between this thin client and the long-lived host it attached to, and the notice
//! the client shows for it. Pure text and comparison: the client never
//! restarts, stops or signals the host on its own; it tells the user what the options are (the
//! explicit live-upgrade prompt built on these facts is `super::upgrade`).
//!
//! A host too old for the thin client at all (protocol 1, or no `compose` capability) is refused
//! at the handshake (`LinkError::HostTooOld`); everything here concerns a host that DOES work
//! but is a different build than this client.

use std::cmp::Ordering;

/// How the host's build relates to this client's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Skew {
    Same,
    HostOlder,
    HostNewer,
    /// Different but not comparable (a non-numeric version string).
    Different,
}

/// Leading numeric components of `v` (`"3.5.0-12-gabc"` -> `[3, 5, 0]`); `None` when there are none.
fn numeric(v: &str) -> Option<Vec<u64>> {
    let core = v.trim().trim_start_matches('v').split(|c: char| c == '-' || c == '+' || c.is_whitespace()).next()?;
    let parts: Option<Vec<u64>> = core.split('.').map(|p| p.parse().ok()).collect();
    parts.filter(|p| !p.is_empty())
}

/// Compares `host` against `client` (both `BILTERM_VERSION`-style strings).
pub fn assess(client: &str, host: &str) -> Skew {
    if client.trim() == host.trim() {
        return Skew::Same;
    }
    match (numeric(client), numeric(host)) {
        (Some(c), Some(h)) => match h.cmp(&c) {
            Ordering::Less => Skew::HostOlder,
            Ordering::Greater => Skew::HostNewer,
            // Same numbers, different build suffix (a dev build against a release, say).
            Ordering::Equal => Skew::Different,
        },
        _ => Skew::Different,
    }
}

/// The notice for a skewed host, or `None` when the builds match. States the facts and the
/// options; nothing is done automatically.
pub fn skew_notice(client: &str, host: &str) -> Option<String> {
    let relation = match assess(client, host) {
        Skew::Same => return None,
        Skew::HostOlder => "older",
        Skew::HostNewer => "newer",
        Skew::Different => "a different build",
    };
    let fix = match assess(client, host) {
        Skew::HostNewer => "Update this client's binary to match, or keep going.",
        _ => "Upgrade the host in place with `bilterm daemon restart --live` (every shell keeps running), or keep going.",
    };
    Some(format!(
        "host is {relation} (host v{host}, this client v{client}); it was left running. {fix} `bilterm daemon stop main` ends it and every terminal."
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_numerically_not_lexically() {
        assert_eq!(assess("3.5.0", "3.5.0"), Skew::Same);
        assert_eq!(assess("3.5.0", "3.4.4"), Skew::HostOlder);
        assert_eq!(assess("3.5.0", "3.10.0"), Skew::HostNewer);
        assert_eq!(assess("3.5.0", "v3.5.1"), Skew::HostNewer);
        assert_eq!(assess("3.5.0", "3.5"), Skew::HostOlder, "3.5 < 3.5.0 as component lists");
        assert_eq!(assess("3.5.0", "3.5.0-5-gdeadbee"), Skew::Different);
        assert_eq!(assess("3.5.0", "weird"), Skew::Different);
        assert_eq!(assess("3.5.0", ""), Skew::Different);
    }

    #[test]
    fn matching_builds_say_nothing_and_skew_names_the_options() {
        assert_eq!(skew_notice("3.5.0", "3.5.0"), None);
        let old = skew_notice("3.5.0", "3.4.4").unwrap();
        for needle in ["older", "v3.4.4", "v3.5.0", "daemon restart --live", "daemon stop main", "left running"] {
            assert!(old.contains(needle), "{needle} in {old}");
        }
        let new = skew_notice("3.5.0", "3.6.0").unwrap();
        assert!(new.contains("newer") && new.contains("Update this client"), "{new}");
        assert!(!new.contains("restart --live"), "a newer host is not upgraded from an older client");
        assert!(skew_notice("3.5.0", "dev").unwrap().contains("different build"));
    }

    #[test]
    fn identical_build_host_and_client_show_no_notice() {
        // The host advertises `advertised_version()`; the client compares `VERSION`. Same binary
        // (or same tree) must never produce a skew notice, dev suffix or not.
        let host = crate::attach::host::advertised_version();
        assert_eq!(assess(crate::version_info::VERSION, host), Skew::Same);
        assert_eq!(skew_notice(crate::version_info::VERSION, host), None);
        let dev = "3.5.0-4-gdeadbee-dirty";
        assert_eq!(skew_notice(dev, dev), None, "identical dev builds");
    }

    #[test]
    fn a_real_skew_still_shows_the_notice() {
        assert!(skew_notice("3.5.0-4-gdeadbee", "3.5.0-7-gcafef00").unwrap().contains("different build"));
        assert!(skew_notice("3.5.0-4-gdeadbee", "3.4.4").unwrap().contains("older"));
        assert!(skew_notice("3.5.0", "3.6.0-1-gabc").unwrap().contains("newer"));
    }
}
