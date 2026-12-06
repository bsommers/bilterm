//! Target resolution with an ambiguity guard (plan 5.3), ported from the reference prototype's
//! router. Order: reply-map `pane_key` -> full coordinate (`coords.resolve`) -> exact pane ref
//! (`wN:pM`, `pM`) -> `@selector` -> exact agent name or project (then `_`/`-` folding) ->
//! substring of title/project (read verbs only). Exactly one match executes; zero or several
//! refuse with up to [`MAX_CANDIDATES`] candidates.

use crate::api::JsonValue;
use crate::bridge::HostRpc;
use crate::bridge::parse::TargetRef;

/// Most candidates listed in an ambiguity reply.
pub const MAX_CANDIDATES: usize = 10;

/// One pane as `pane.list` reports it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PaneInfo {
    pub id: usize,
    pub pane_key: String,
    pub pane_ref: String,
    pub coord: String,
    pub title: String,
    pub state: String,
    pub profile: Option<String>,
    /// Agent status name (identity token).
    pub name: Option<String>,
    /// Agent-mail name (`@bob`).
    pub agent_name: Option<String>,
    pub project: Option<String>,
    pub agent: bool,
    pub focused: bool,
    pub host_ptys: bool,
    pub read_only: bool,
    pub echo_lock: bool,
}

impl PaneInfo {
    fn from_json(v: &JsonValue) -> Option<Self> {
        let s = |k: &str| v.get(k).and_then(JsonValue::as_str).map(str::to_string);
        let b = |k: &str| v.get(k).and_then(JsonValue::as_bool).unwrap_or(false);
        let id = v.get("id").and_then(JsonValue::as_usize)?;
        Some(Self {
            id,
            pane_key: s("pane_key")?,
            pane_ref: s("ref").unwrap_or_else(|| format!("w1:p{id}")),
            coord: s("coord").unwrap_or_default(),
            title: s("title").unwrap_or_default(),
            state: s("state").unwrap_or_else(|| "unknown".to_string()),
            profile: s("profile"),
            name: s("name"),
            agent_name: s("agent_name"),
            project: s("project"),
            agent: b("agent"),
            focused: b("focused"),
            host_ptys: b("host_ptys"),
            read_only: b("read_only"),
            echo_lock: b("echo_lock"),
        })
    }

    /// The label shown to humans: coordinate when known, else the pane ref.
    pub fn label(&self) -> &str {
        if self.coord.is_empty() { &self.pane_ref } else { &self.coord }
    }

    /// One candidate / `!list` line.
    pub fn line(&self) -> String {
        let kind = self.profile.as_deref().unwrap_or(if self.agent { "agent" } else { "shell" });
        format!("`{}` `{}` {} {} `{}`", self.label(), self.pane_ref, kind, self.state, self.project.as_deref().unwrap_or("-"))
    }
}

/// Live panes from `pane.list`.
pub fn snapshot(rpc: &mut dyn HostRpc) -> Result<Vec<PaneInfo>, String> {
    let r = rpc.call("pane.list", JsonValue::obj([] as [(&str, JsonValue); 0]))?;
    let panes = r.get("panes").and_then(JsonValue::as_array).ok_or("pane.list: malformed reply")?;
    Ok(panes.iter().filter_map(PaneInfo::from_json).collect())
}

/// Why a target did not resolve to exactly one pane. `Display` is the chat reply.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ResolveError {
    Missing,
    NotFound(String),
    /// The alert's pane is gone (closed, id reused, or a host restart).
    Stale(String),
    Ambiguous { query: String, total: usize, candidates: Vec<PaneInfo> },
    /// Only a substring matched, and the verb writes.
    SubstringWrite { query: String, candidates: Vec<PaneInfo> },
}

impl std::fmt::Display for ResolveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let list = |c: &[PaneInfo]| c.iter().map(PaneInfo::line).collect::<Vec<_>>().join("\n");
        match self {
            Self::Missing => write!(f, "Missing target. Run `!list` to see live targets."),
            Self::NotFound(q) => write!(f, "No matching agent/pane for `{q}`. Run `!list` to see live targets."),
            Self::Stale(why) => write!(f, "The pane this alert was about is gone ({why}). Run `!list`."),
            Self::Ambiguous { query, total, candidates } => {
                let first = candidates.first().map_or("<coord>", PaneInfo::label);
                write!(
                    f,
                    "Ambiguous target `{query}` matched {total} panes; re-send with an exact coordinate:\n{}\ne.g. `!prompt {first} ...`",
                    list(candidates)
                )
            }
            Self::SubstringWrite { query, candidates } => {
                let first = candidates.first().map_or("<coord>", PaneInfo::label);
                write!(
                    f,
                    "`{query}` only matches by substring, which is read-only; use an exact coordinate:\n{}\ne.g. `!prompt {first} ...`",
                    list(candidates)
                )
            }
        }
    }
}

fn norm(s: &str) -> String {
    s.trim().to_ascii_lowercase().replace('_', "-")
}

fn is_full_coord(q: &str) -> bool {
    let mut it = q.split(':');
    let d = it.next().and_then(|d| d.strip_prefix('d'));
    let w = it.next().and_then(|w| w.strip_prefix('w'));
    d.is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit())) && w.is_some_and(|w| !w.is_empty())
}

fn pick(query: &str, matches: Vec<PaneInfo>) -> Result<PaneInfo, ResolveError> {
    match matches.len() {
        0 => Err(ResolveError::NotFound(query.to_string())),
        1 => Ok(matches.into_iter().next().expect("one match")),
        total => Err(ResolveError::Ambiguous {
            query: query.to_string(),
            total,
            candidates: matches.into_iter().take(MAX_CANDIDATES).collect(),
        }),
    }
}

/// `@selector` over the snapshot (the host's own selector picks the first match; the bridge needs
/// every match so it can refuse ambiguity).
fn selector_matches(sel: &str, panes: &[PaneInfo]) -> Vec<PaneInfo> {
    let n = sel.to_ascii_lowercase();
    let state = match n.as_str() {
        "errored" | "error" => Some("errored"),
        s @ ("idle" | "working" | "blocked" | "done") => Some(s),
        _ => None,
    };
    if let Some(st) = state {
        return panes.iter().filter(|p| p.state == st).cloned().collect();
    }
    if n == "focused" || n == "active" {
        return panes.iter().filter(|p| p.focused).cloned().collect();
    }
    let exact: Vec<PaneInfo> = panes.iter().filter(|p| p.agent_name.as_deref().is_some_and(|a| a.eq_ignore_ascii_case(&n))).cloned().collect();
    if !exact.is_empty() {
        return exact;
    }
    let has = |v: &Option<String>| v.as_deref().is_some_and(|x| x.to_ascii_lowercase().contains(&n));
    panes
        .iter()
        .filter(|p| has(&p.profile) || has(&p.agent_name) || has(&p.name) || p.title.to_ascii_lowercase().contains(&n))
        .cloned()
        .collect()
}

/// Resolves `target` against `panes`. `write` = the verb writes (substring tier refused).
pub fn resolve(rpc: &mut dyn HostRpc, panes: &[PaneInfo], target: &TargetRef, write: bool, reply_key: Option<&str>) -> Result<PaneInfo, ResolveError> {
    let raw = match target {
        TargetRef::None => return Err(ResolveError::Missing),
        TargetRef::Explicit(q) => q.trim().to_string(),
        TargetRef::Reply { fallback, .. } => {
            // Step 1: the reply map's pane_key (rename-safe; refuses a reused id).
            if let Some(key) = reply_key {
                let r = rpc.call("coords.resolve", JsonValue::obj([("pane_key", JsonValue::String(key.to_string()))]));
                return match r {
                    Ok(_) => panes.iter().find(|p| p.pane_key == key).cloned().ok_or_else(|| ResolveError::Stale("pane closed".into())),
                    Err(e) => Err(ResolveError::Stale(e)),
                };
            }
            fallback.clone().ok_or(ResolveError::Missing)?
        }
    };
    let query = raw.strip_prefix("bilterm:").unwrap_or(&raw).trim().to_string();
    if query.is_empty() {
        return Err(ResolveError::Missing);
    }
    // Step 2: full coordinate (may contain wildcards, so it can match several panes).
    if is_full_coord(&query) {
        let r = rpc
            .call("coords.resolve", JsonValue::obj([("coord", JsonValue::String(query.clone()))]))
            .map_err(|e| ResolveError::NotFound(format!("{query}: {e}")))?;
        let ids: Vec<usize> = r.get("panes").and_then(JsonValue::as_array).unwrap_or(&[]).iter().filter_map(JsonValue::as_usize).collect();
        return pick(&raw, panes.iter().filter(|p| ids.contains(&p.id)).cloned().collect());
    }
    let q = query.to_ascii_lowercase();
    // Step 3: exact pane ref.
    let short = q.strip_prefix('p').filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    let by_ref: Vec<PaneInfo> = panes
        .iter()
        .filter(|p| p.pane_ref.eq_ignore_ascii_case(&q) || p.pane_key == query || short.is_some_and(|n| p.id.to_string() == n))
        .cloned()
        .collect();
    if !by_ref.is_empty() {
        return pick(&raw, by_ref);
    }
    // Step 4: @selector (all matches; ambiguity refuses).
    if let Some(sel) = q.strip_prefix('@') {
        return pick(&raw, selector_matches(sel, panes));
    }
    // Step 5: exact agent name or project, then with `_`/`-` folding.
    let eq = |v: &Option<String>| v.as_deref().is_some_and(|x| x.eq_ignore_ascii_case(&q));
    let exact: Vec<PaneInfo> = panes.iter().filter(|p| eq(&p.agent_name) || eq(&p.name) || eq(&p.project)).cloned().collect();
    if !exact.is_empty() {
        return pick(&raw, exact);
    }
    let qn = norm(&q);
    let fold = |v: &Option<String>| v.as_deref().is_some_and(|x| norm(x) == qn);
    let folded: Vec<PaneInfo> = panes.iter().filter(|p| fold(&p.agent_name) || fold(&p.name) || fold(&p.project)).cloned().collect();
    if !folded.is_empty() {
        return pick(&raw, folded);
    }
    // Step 6: substring of title/project; read-only.
    let sub: Vec<PaneInfo> = panes
        .iter()
        .filter(|p| p.title.to_ascii_lowercase().contains(&q) || p.project.as_deref().is_some_and(|x| x.to_ascii_lowercase().contains(&q)))
        .cloned()
        .collect();
    if write && !sub.is_empty() {
        return Err(ResolveError::SubstringWrite { query: raw, candidates: sub.into_iter().take(MAX_CANDIDATES).collect() });
    }
    pick(&raw, sub)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Answers `coords.resolve` from a fixed table.
    struct Coords(Vec<(&'static str, Vec<usize>)>);
    impl HostRpc for Coords {
        fn call(&mut self, method: &str, params: JsonValue) -> Result<JsonValue, String> {
            assert_eq!(method, "coords.resolve");
            if let Some(k) = params.get("pane_key").and_then(JsonValue::as_str) {
                return if k.ends_with(".1") { Ok(JsonValue::Null) } else { Err("pane_key generation mismatch".into()) };
            }
            let c = params.get("coord").and_then(JsonValue::as_str).unwrap();
            let ids = self.0.iter().find(|(k, _)| *k == c).map(|(_, v)| v.clone()).unwrap_or_default();
            Ok(JsonValue::obj([("panes", JsonValue::Array(ids.into_iter().map(|i| JsonValue::Number(i as i64)).collect()))]))
        }
    }

    fn pane(id: usize, name: &str, project: &str, title: &str) -> PaneInfo {
        PaneInfo {
            id,
            pane_key: format!("k.{id}.1"),
            pane_ref: format!("w1:p{id}"),
            coord: format!("d0:w1:main:y{id}"),
            title: title.into(),
            state: "idle".into(),
            name: Some(name.into()),
            project: Some(project.into()),
            agent: true,
            ..PaneInfo::default()
        }
    }

    /// The prototype's router fixture: solvers, laser_pane (laser-cutter), ro.
    fn fixture() -> Vec<PaneInfo> {
        vec![
            pane(2, "solvers", "solvers", "bill@host:~/src/math-OR/solvers [#2]"),
            pane(9, "laser_pane", "laser-cutter", "bill@host:~/src/maker/laser-cutter [#9]"),
            pane(10, "ro_pane", "ro", "bill@host:~/src/ro [#10]"),
            pane(11, "dup1", "dup", "Dup 1"),
            pane(12, "dup2", "dup", "Dup 2"),
        ]
    }

    fn ex(s: &str) -> TargetRef {
        TargetRef::Explicit(s.into())
    }

    fn go(t: &TargetRef, write: bool) -> Result<usize, ResolveError> {
        let mut rpc = Coords(vec![("d0:w1:OR-Math:y2", vec![2]), ("d0:w1:*:y*", vec![2, 9, 10])]);
        resolve(&mut rpc, &fixture(), t, write, None).map(|p| p.id)
    }

    #[test]
    fn routes_project_and_underscore_variant() {
        assert_eq!(go(&ex("laser-cutter"), true), Ok(9));
        assert_eq!(go(&ex("laser_cutter"), true), Ok(9));
        assert_eq!(go(&ex("LASER_PANE"), true), Ok(9));
        let reply = TargetRef::Reply { message_id: "m".into(), fallback: Some("laser_cutter".into()) };
        assert_eq!(go(&reply, true), Ok(9));
    }

    #[test]
    fn explicit_coordinate_and_refs() {
        assert_eq!(go(&ex("d0:w1:OR-Math:y2"), true), Ok(2));
        assert_eq!(go(&ex("bilterm:d0:w1:OR-Math:y2"), true), Ok(2));
        assert_eq!(go(&ex("w1:p9"), true), Ok(9));
        assert_eq!(go(&ex("p10"), true), Ok(10));
        assert_eq!(go(&ex("k.9.1"), true), Ok(9));
        assert!(matches!(go(&ex("d0:w1:Nope:y1"), true), Err(ResolveError::NotFound(_))));
        assert!(matches!(go(&ex("d0:w1:*:y*"), false), Err(ResolveError::Ambiguous { total: 3, .. })));
    }

    #[test]
    fn ambiguous_target_fails_closed() {
        let e = go(&ex("dup"), true).unwrap_err();
        let text = e.to_string();
        assert!(text.contains("Ambiguous target `dup` matched 2 panes"), "{text}");
        assert!(text.contains("w1:p11") && text.contains("w1:p12") && text.contains("!prompt d0:w1:main:y11"), "{text}");
    }

    #[test]
    fn candidates_capped_at_ten() {
        let panes: Vec<PaneInfo> = (1..=13).map(|i| pane(i, &format!("n{i}"), "same", "t")).collect();
        let mut rpc = Coords(vec![]);
        match resolve(&mut rpc, &panes, &ex("same"), false, None) {
            Err(ResolveError::Ambiguous { total, candidates, .. }) => assert_eq!((total, candidates.len()), (13, MAX_CANDIDATES)),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn substring_is_read_only() {
        assert_eq!(go(&ex("math-or"), false), Ok(2));
        assert!(matches!(go(&ex("math-or"), true), Err(ResolveError::SubstringWrite { .. })));
        assert!(matches!(go(&ex("zzz"), false), Err(ResolveError::NotFound(_))));
    }

    #[test]
    fn selectors_resolve_locally_and_refuse_many() {
        let mut panes = fixture();
        panes[1].state = "blocked".into();
        panes[0].agent_name = Some("bob".into());
        panes[3].profile = Some("claude".into());
        let mut rpc = Coords(vec![]);
        let mut r = |t: &str| resolve(&mut rpc, &panes, &ex(t), true, None).map(|p| p.id);
        assert_eq!(r("@blocked"), Ok(9));
        assert_eq!(r("@bob"), Ok(2));
        assert_eq!(r("@claude"), Ok(11));
        assert!(matches!(r("@idle"), Err(ResolveError::Ambiguous { total: 4, .. })));
        assert!(matches!(r("@errored"), Err(ResolveError::NotFound(_))));
    }

    #[test]
    fn reply_key_first_and_stale_refuses() {
        let mut rpc = Coords(vec![]);
        let reply = TargetRef::Reply { message_id: "m".into(), fallback: Some("dup".into()) };
        assert_eq!(resolve(&mut rpc, &fixture(), &reply, true, Some("k.10.1")).map(|p| p.id), Ok(10));
        assert!(matches!(resolve(&mut rpc, &fixture(), &reply, true, Some("k.10.7")), Err(ResolveError::Stale(_))));
        assert_eq!(resolve(&mut rpc, &fixture(), &TargetRef::None, false, None), Err(ResolveError::Missing));
    }
}
