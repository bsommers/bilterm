//! Headless WindowManager tests of the paced restore (R1): fake clock, no real shells.

use super::*;
use crate::wm::SplitDirection;

/// A WM with `n` panes whose saved running command is `cmd_for(i)`, snapshotted and restored into
/// a fresh WM (as a restart would).
fn restored_wm(n: usize, cmd_for: impl Fn(usize) -> String, tweak: impl Fn(&mut WindowManager)) -> WindowManager {
    let mut wm = WindowManager::new_headless(24, 80);
    let mut ids = vec![wm.active_pane_id()];
    for _ in 1..n {
        ids.push(wm.split_focused(SplitDirection::Vertical).unwrap());
    }
    for (i, id) in ids.iter().enumerate() {
        wm.panes_mut().get_mut(id).unwrap().prompt_mut().running_command = Some(cmd_for(i));
    }
    let saved = wm.snapshot_session("t");
    let mut fresh = WindowManager::new_headless(24, 80);
    tweak(&mut fresh);
    fresh.apply_saved_session_snapshot(&saved);
    fresh
}

/// Ticks `wm` every 100 ms of fake time. A launched pane "prints a banner" `boot_ms` later.
/// Returns `(launch times by pane, peak simultaneous starting, time of the last launch)`.
fn run(wm: &mut WindowManager, end_ms: u64, boot_ms: u64) -> (Vec<(u64, PaneId)>, usize, u64) {
    let mut launched: Vec<(u64, PaneId)> = Vec::new();
    let mut boots: Vec<(u64, PaneId)> = Vec::new();
    let mut peak = 0;
    let mut t = 0;
    while t <= end_ms {
        boots.retain(|(at, id)| {
            if *at <= t {
                wm.panes_mut().get_mut(id).unwrap().process_pty_output(b"welcome\r\n");
                false
            } else {
                true
            }
        });
        wm.restore_tick_ms(t);
        let ids: Vec<PaneId> = wm.panes().keys().copied().collect();
        for id in ids {
            let wrote = !wm.panes()[&id].last_pty_write().is_empty();
            if wrote && !launched.iter().any(|(_, p)| *p == id) {
                launched.push((t, id));
                boots.push((t + boot_ms, id));
            }
        }
        peak = peak.max(wm.restore_run.sched.summary().starting);
        t += 100;
    }
    let last = launched.last().map_or(0, |(t, _)| *t);
    (launched, peak, last)
}

fn open_gates(wm: &mut WindowManager) {
    wm.restore_set_sample(SysSample { load_per_core: Some(0.1), mem_available_mb: Some(64_000) });
}

#[test]
fn restoring_27_agents_never_starts_more_than_two_and_drains_in_about_a_minute_or_two() {
    let mut wm = restored_wm(27, |i| format!("claude --session-{i}"), open_gates);
    assert_eq!(wm.pane_count(), 27);
    // Nothing is written at restore time any more.
    assert!(wm.panes().values().all(|p| p.last_pty_write().is_empty()), "restore must enqueue, not burst");
    assert_eq!(wm.restore_run.sched.summary().queued, 27);
    let (launched, peak, last) = run(&mut wm, 200_000, 3_000);
    assert_eq!(launched.len(), 27, "every agent is launched");
    assert!(peak <= 2, "peak simultaneous launches was {peak}");
    assert_eq!(peak, 2);
    assert!((60_000..=120_000).contains(&last), "drain took {last} ms");
    // The focused pane starts first.
    assert_eq!(launched[0].1, wm.active_pane_id());
    assert_eq!(wm.restore_run.sched.summary().started, 27);
}

#[test]
fn other_commands_are_parked_pretyped_and_launched_on_request() {
    let mut wm = restored_wm(
        3,
        |i| ["make deploy", "claude", "tail -f /var/log/x"][i].to_string(),
        open_gates,
    );
    let ids: Vec<PaneId> = wm.panes().keys().copied().collect();
    let (deploy, claude, tail) = (ids[0], ids[1], ids[2]);
    let (launched, _, _) = run(&mut wm, 30_000, 500);
    let started: Vec<PaneId> = launched.iter().map(|(_, p)| *p).collect();
    assert!(started.contains(&claude) && started.contains(&tail));
    assert!(!started.contains(&deploy), "an `other` command is parked, never run");
    let p = &wm.panes()[&deploy];
    assert!(p.last_pty_write().is_empty());
    assert_eq!(p.prompt().text(), "make deploy", "parked command is pre-typed in the prompt");
    assert!(p.status_message().unwrap_or("").contains("parked"));
    assert_eq!(wm.restore_run.sched.state_of(deploy), Some(JobState::Parked));

    // `:restore now <pane>` runs it.
    wm.apply(crate::action::Action::RestoreNow(Some(deploy))).unwrap();
    assert_eq!(wm.panes()[&deploy].last_pty_write(), b"make deploy\n");
    assert_eq!(wm.panes()[&deploy].prompt().text(), "", "pre-typed text is cleared on launch");
}

#[test]
fn enter_on_a_parked_pane_counts_as_launched_and_restore_all_queues_the_rest() {
    let mut wm = restored_wm(3, |i| format!("make t{i}"), open_gates);
    let ids: Vec<PaneId> = wm.panes().keys().copied().collect();
    assert_eq!(wm.restore_run.sched.summary().parked, 3);
    // The user presses Enter: the editor text is submitted and cleared.
    wm.panes_mut().get_mut(&ids[0]).unwrap().prompt_mut().set_text("");
    wm.restore_tick_ms(100);
    assert_eq!(wm.restore_run.sched.state_of(ids[0]), Some(JobState::Started));
    wm.apply(crate::action::Action::RestoreAll).unwrap();
    assert_eq!(wm.restore_run.sched.summary().queued, 2);
    let (launched, _, _) = run(&mut wm, 10_000, 200);
    assert_eq!(launched.len(), 2);
    assert!(wm.restore_tile_label(ids[0]).is_none());
}

#[test]
fn pause_resume_status_and_rpc_data() {
    let mut wm = restored_wm(2, |_| "claude".to_string(), open_gates);
    wm.apply(crate::action::Action::RestorePause).unwrap();
    let (launched, _, _) = run(&mut wm, 5_000, 200);
    assert!(launched.is_empty(), "paused");
    wm.apply(crate::action::Action::RestoreStatus).unwrap();
    let j = crate::api::json::JsonValue::parse(&wm.take_command_data().unwrap()).unwrap();
    assert_eq!(j.get("paused").and_then(crate::api::json::JsonValue::as_bool), Some(true));
    assert_eq!(j.get("queued").and_then(|v| if let crate::api::json::JsonValue::Number(n) = v { Some(*n) } else { None }), Some(2));
    wm.apply(crate::action::Action::RestoreResume).unwrap();
    let (launched, _, _) = run(&mut wm, 10_000, 200);
    assert_eq!(launched.len(), 2);
}

#[test]
fn layout_only_parks_everything_and_off_tracks_nothing() {
    let mut wm = restored_wm(2, |_| "claude".to_string(), |w| {
        open_gates(w);
        w.config_mut().restore.mode = RestoreMode::LayoutOnly;
    });
    assert_eq!(wm.restore_run.sched.summary().parked, 2);
    assert!(run(&mut wm, 5_000, 200).0.is_empty());
    let wm = restored_wm(2, |_| "claude".to_string(), |w| w.config_mut().restore.mode = RestoreMode::Off);
    assert!(wm.restore_run.sched.all_panes().is_empty());
}

#[test]
fn session_restore_processes_runs_other_commands_paced() {
    let mut wm = restored_wm(3, |i| format!("make t{i}"), |w| {
        open_gates(w);
        w.config_mut().session_restore_processes = true;
    });
    let (launched, peak, _) = run(&mut wm, 10_000, 200);
    assert_eq!(launched.len(), 3);
    assert!(peak <= 4);
}
