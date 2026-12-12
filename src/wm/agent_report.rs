//! A conversation id reported by the agent's own hook (R4, RPC `agent.session.report`): the
//! strongest source, stored on the one pane the report names.

use std::time::{Instant, SystemTime, UNIX_EPOCH};

use super::WindowManager;
use super::agent_ident::{IdSource, valid_id};
use super::agent_resume;
use crate::pane::{PaneId, SavedAgent};

/// Accepted `state` values; `ready` / `idle` also end the restore start-up wait.
const STATES: &[&str] = &["ready", "idle", "working", "blocked"];

impl WindowManager {
    /// Records `id` as the conversation of `agent` in `pane`. Refused for an unknown pane, an
    /// agent without a resume form, a malformed id, or a pane detected to run another agent (a
    /// nested or hook-compatible CLI must not take over its host's pane).
    /// `reporter` is the pid of the hook's process (`None` for a manual `ctl` report): it must
    /// descend from the pane's foreground agent ([`super::agent_ancestry`]).
    pub fn report_agent_session(
        &mut self,
        pane: PaneId,
        agent: &str,
        id: &str,
        state: Option<&str>,
        reporter: Option<u32>,
    ) -> Result<(), String> {
        if !agent_resume::supports(agent) {
            return Err("unknown agent".to_string());
        }
        if !valid_id(id) {
            return Err("invalid session id".to_string());
        }
        if state.is_some_and(|s| !STATES.contains(&s)) {
            return Err("'state' must be ready, idle, working or blocked".to_string());
        }
        let p = self.panes.get_mut(&pane).ok_or_else(|| format!("pane #{pane} not found"))?;
        if let Some(running) = p.activity().agent.as_deref()
            && running != agent
        {
            return Err(format!("pane #{pane} runs {running}, not {agent}"));
        }
        let fg = super::fg_probe::probe_foreground(p);
        // Without a local PTY or a probe (remote, model-only, Windows) there is nothing to check.
        if let (Some(reporter), Some(shell), Some(job)) = (reporter, p.child_pid(), fg.pid) {
            super::agent_ancestry::from_foreground(reporter, shell, job, super::agent_ancestry::read_proc)?;
        }
        let typed = p.resolve_running_command();
        let prev = p.saved_agent().filter(|a| a.agent == agent);
        let saved = SavedAgent {
            agent: agent.to_string(),
            session_id: Some(id.to_string()),
            id_source: IdSource::Hook,
            resume_flags: typed
                .map(|t| agent_resume::resume_flags(agent, &t))
                .or_else(|| prev.map(|a| a.resume_flags.clone()))
                .unwrap_or_default(),
            fg_pid_start: if fg.shell { None } else { fg.start },
            observed_at: SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()),
        };
        p.set_saved_agent(Some(saved), Instant::now());
        if matches!(state, Some("ready" | "idle")) {
            self.restore_report_ready(pane);
        }
        Ok(())
    }

}
