//! `agent.events` transition feed (chat bridge CB0, plan section 4.2).
//!
//! [`WindowManager::update_agent_states`] reports every [`AgentState`] change here. Changes go
//! into a bounded ring ([`EVENT_RING_CAP`]) with a monotonic `seq`; a reader that falls behind
//! the ring gets `gap = true` and resyncs from `pane.list` / `agent.list`. `working <-> idle`
//! flips are held for the debounce window (`[agents.events] debounce_ms`, default 2 s): a flip
//! that reverses inside the window cancels out, so chat does not get spammed by flapping agents.
//! Everything else (blocked, done, errored, first sighting) is published at once.

use std::collections::{BTreeMap, VecDeque};
use std::time::{Duration, Instant};

use crate::pane::PaneId;
use crate::wm::WindowManager;
use crate::wm::agent_state::AgentState;

/// Events kept for readers; older ones are dropped (readers then see `gap`).
pub const EVENT_RING_CAP: usize = 1024;
/// Upper bound on the configurable debounce window.
pub const MAX_DEBOUNCE: Duration = Duration::from_secs(60);

/// One state change raised by the tracker (before identity enrichment).
#[derive(Clone, Debug)]
pub struct Transition {
    pub pane_id: PaneId,
    /// `None` on the first sighting of a pane.
    pub from: Option<AgentState>,
    pub to: AgentState,
    /// Identity token (`claude`, `bash`, `#3`).
    pub name: String,
    /// Matched `[agents.<name>]` profile, if any.
    pub kind: Option<String>,
}

/// One published event, as served by `agent.events`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentEvent {
    pub seq: u64,
    /// Wall-clock time of the transition (ms since the Unix epoch).
    pub at_ms: u64,
    pub pane_id: PaneId,
    pub pane_key: String,
    pub coord: Option<String>,
    pub pane_ref: String,
    pub kind: Option<String>,
    /// Agent-mail name when set, else the identity token.
    pub name: String,
    /// Base name of the pane's tracked working directory.
    pub project: Option<String>,
    pub from: Option<AgentState>,
    pub to: AgentState,
}

/// Bounded, debounced event ring stored on the agent tracker.
#[derive(Clone, Debug, Default)]
pub struct AgentEventRing {
    events: VecDeque<AgentEvent>,
    last_seq: u64,
    /// Held `working <-> idle` flips per pane, with the instant they happened.
    pending: BTreeMap<PaneId, (AgentEvent, Instant)>,
}

fn is_flap(from: Option<AgentState>, to: AgentState) -> bool {
    let wi = |s: AgentState| matches!(s, AgentState::Working | AgentState::Idle);
    from.is_some_and(wi) && wi(to)
}

impl AgentEventRing {
    /// Records one enriched transition at `at` (`seq` is assigned on publish).
    pub fn record(&mut self, mut ev: AgentEvent, at: Instant, debounce: Duration) {
        let mut held_since = at;
        if let Some((prev, t)) = self.pending.remove(&ev.pane_id) {
            if prev.from == Some(ev.to) {
                return; // A flap that reversed inside the window: nothing happened.
            }
            ev.from = prev.from;
            held_since = t;
        }
        if !debounce.is_zero() && is_flap(ev.from, ev.to) {
            self.pending.insert(ev.pane_id, (ev, held_since));
            return;
        }
        self.publish(ev);
    }

    /// Publishes every held flip older than `debounce`, oldest first.
    pub fn flush(&mut self, now: Instant, debounce: Duration) {
        let mut due: Vec<(Instant, PaneId)> = self
            .pending
            .iter()
            .filter(|(_, (_, t))| now.saturating_duration_since(*t) >= debounce)
            .map(|(&id, (_, t))| (*t, id))
            .collect();
        due.sort();
        for (_, id) in due {
            if let Some((ev, _)) = self.pending.remove(&id) {
                self.publish(ev);
            }
        }
    }

    fn publish(&mut self, mut ev: AgentEvent) {
        self.last_seq += 1;
        ev.seq = self.last_seq;
        self.events.push_back(ev);
        while self.events.len() > EVENT_RING_CAP {
            self.events.pop_front();
        }
    }

    /// Sequence number of the newest published event (0 before the first).
    pub fn head(&self) -> u64 {
        self.last_seq
    }

    /// Events newer than `since`, plus whether the reader missed events: it fell behind the ring,
    /// or `since` is ahead of this ring (a cursor from an earlier host process).
    pub fn since(&self, since: u64) -> (Vec<&AgentEvent>, bool) {
        if since > self.last_seq {
            return (Vec::new(), true);
        }
        let gap = self.events.front().is_some_and(|e| since + 1 < e.seq);
        (self.events.iter().filter(|e| e.seq > since).collect(), gap)
    }
}

fn wall_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

impl WindowManager {
    fn agent_events_debounce(&self) -> Duration {
        Duration::from_millis(self.config().agents.events.debounce_ms).min(MAX_DEBOUNCE)
    }

    /// Enriches tracker transitions with pane identity and feeds them to the ring.
    pub(crate) fn note_agent_transitions(&mut self, transitions: Vec<Transition>, now: Instant) {
        let debounce = self.agent_events_debounce();
        let at_ms = wall_ms();
        for t in transitions {
            let pane = self.pane(t.pane_id);
            let project = pane
                .and_then(|p| p.tracked_cwd.as_ref())
                .and_then(|d| d.file_name())
                .map(|n| n.to_string_lossy().into_owned());
            let ev = AgentEvent {
                seq: 0,
                at_ms,
                pane_id: t.pane_id,
                pane_key: self.pane_key(t.pane_id).unwrap_or_default(),
                coord: self.coord_of(t.pane_id).map(|c| c.to_path()),
                pane_ref: format!("w1:p{}", t.pane_id),
                kind: t.kind,
                name: self.agent_mail().name_for_pane(t.pane_id).map_or(t.name, str::to_string),
                project,
                from: t.from,
                to: t.to,
            };
            self.agents.events.record(ev, now, debounce);
        }
        self.agents.events.flush(now, debounce);
    }

    /// The `agent.events` ring (read side).
    pub fn agent_events(&self) -> &AgentEventRing {
        &self.agents.events
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use AgentState::*;

    fn ev(pane: PaneId, from: Option<AgentState>, to: AgentState) -> AgentEvent {
        AgentEvent {
            seq: 0,
            at_ms: 0,
            pane_id: pane,
            pane_key: String::new(),
            coord: None,
            pane_ref: String::new(),
            kind: None,
            name: String::new(),
            project: None,
            from,
            to,
        }
    }

    const D: Duration = Duration::from_secs(2);

    #[test]
    fn transitions_publish_in_order_with_seq() {
        let mut r = AgentEventRing::default();
        let t0 = Instant::now();
        r.record(ev(1, None, Working), t0, D);
        r.record(ev(1, Some(Working), Blocked), t0, D);
        r.record(ev(2, Some(Idle), Done), t0, D);
        let (got, gap) = r.since(0);
        assert!(!gap);
        let seqs: Vec<(u64, PaneId, AgentState)> = got.iter().map(|e| (e.seq, e.pane_id, e.to)).collect();
        assert_eq!(seqs, vec![(1, 1, Working), (2, 1, Blocked), (3, 2, Done)]);
        assert_eq!(r.since(2).0.len(), 1);
        assert_eq!(r.head(), 3);
    }

    #[test]
    fn working_idle_flap_inside_window_is_collapsed() {
        let mut r = AgentEventRing::default();
        let t0 = Instant::now();
        r.record(ev(1, Some(Working), Idle), t0, D);
        r.record(ev(1, Some(Idle), Working), t0 + Duration::from_millis(500), D);
        r.flush(t0 + Duration::from_secs(5), D);
        assert_eq!(r.head(), 0, "a reversed flap publishes nothing");
        // A flip that holds past the window is published once.
        r.record(ev(1, Some(Working), Idle), t0 + Duration::from_secs(6), D);
        r.flush(t0 + Duration::from_millis(7000), D);
        assert_eq!(r.head(), 0, "still inside the window");
        r.flush(t0 + Duration::from_secs(8), D);
        let (got, _) = r.since(0);
        assert_eq!(got.len(), 1);
        assert_eq!((got[0].from, got[0].to), (Some(Working), Idle));
    }

    #[test]
    fn held_flip_merges_into_attention_state() {
        let mut r = AgentEventRing::default();
        let t0 = Instant::now();
        r.record(ev(1, Some(Working), Idle), t0, D);
        r.record(ev(1, Some(Idle), Blocked), t0 + Duration::from_millis(100), D);
        let (got, _) = r.since(0);
        assert_eq!(got.len(), 1);
        assert_eq!((got[0].from, got[0].to), (Some(Working), Blocked));
    }

    #[test]
    fn zero_debounce_publishes_flips_at_once() {
        let mut r = AgentEventRing::default();
        r.record(ev(1, Some(Working), Idle), Instant::now(), Duration::ZERO);
        assert_eq!(r.head(), 1);
    }

    #[test]
    fn falling_behind_the_ring_reports_gap() {
        let mut r = AgentEventRing::default();
        let t0 = Instant::now();
        for i in 0..(EVENT_RING_CAP + 10) {
            let to = if i % 2 == 0 { Blocked } else { Done };
            r.record(ev(1, None, to), t0, D);
        }
        let (got, gap) = r.since(0);
        assert!(gap);
        assert_eq!(got.len(), EVENT_RING_CAP);
        assert_eq!(got[0].seq, 11);
        assert!(!r.since(10).1, "cursor right before the oldest kept event has no gap");
        assert!(r.since(9).1);
        let (none, stale) = r.since(r.head() + 5);
        assert!(none.is_empty() && stale, "a cursor from a newer/other ring is a gap");
    }
}
