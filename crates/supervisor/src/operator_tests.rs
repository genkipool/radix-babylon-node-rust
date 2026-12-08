//! Stop, start and restart asked by the operator.

use super::*;

fn running() -> Supervisor {
    let mut s = Supervisor::new(Policy::default());
    s.on(Event::Started { at: 0 });
    s.on(Event::Probe {
        at: 1,
        health: Health::Up,
    });
    s
}

#[test]
fn an_asked_restart_stops_then_starts_at_once_without_counting_a_failure() {
    let mut s = running();
    assert_eq!(s.on(Event::RestartRequested { at: 10 }), Action::Stop);
    assert_eq!(
        s.phase(),
        Phase::Stopping {
            since: 10,
            then: AfterStop::StartNow
        }
    );
    assert_eq!(s.on(Event::Exited { at: 500 }), Action::StartAt { at: 500 });
    assert_eq!(s.restarts(), 0);
    assert_eq!(s.on(Event::Started { at: 500 }), Action::Nothing);
    assert_eq!(s.phase(), Phase::Booting);
}

#[test]
fn a_held_child_stays_stopped_until_started_again() {
    let mut s = running();
    assert_eq!(s.on(Event::HoldRequested { at: 10 }), Action::Stop);
    assert_eq!(s.on(Event::Exited { at: 20 }), Action::Nothing);
    assert_eq!(s.phase(), Phase::Held);
    // Time passing never starts it.
    assert_eq!(s.on(Event::Tick { at: 10_000_000 }), Action::Nothing);
    assert_eq!(s.on(Event::HoldRequested { at: 30 }), Action::Nothing);
    assert_eq!(
        s.on(Event::ResumeRequested { at: 40 }),
        Action::StartAt { at: 40 }
    );
    assert_eq!(s.phase(), Phase::Waiting { start_at: 40 });
    assert_eq!(s.restarts(), 0);
}

#[test]
fn a_held_child_is_killed_after_the_grace_like_any_stop() {
    let mut s = running();
    s.on(Event::HoldRequested { at: 10 });
    assert_eq!(s.on(Event::Tick { at: 60_010 }), Action::Kill);
}

#[test]
fn start_or_restart_while_waiting_or_held_starts_now() {
    let mut s = running();
    s.on(Event::Exited { at: 5 }); // waiting 1 s
    assert_eq!(
        s.on(Event::RestartRequested { at: 6 }),
        Action::StartAt { at: 6 }
    );
    let mut s = running();
    s.on(Event::Exited { at: 5 });
    assert_eq!(s.on(Event::HoldRequested { at: 6 }), Action::Nothing);
    assert_eq!(s.phase(), Phase::Held);
    assert_eq!(
        s.on(Event::RestartRequested { at: 7 }),
        Action::StartAt { at: 7 }
    );
}

#[test]
fn the_latest_wish_decides_what_follows_a_stop_under_way() {
    let mut s = running();
    s.on(Event::HoldRequested { at: 10 });
    assert_eq!(s.on(Event::ResumeRequested { at: 11 }), Action::Nothing);
    assert_eq!(
        s.phase(),
        Phase::Stopping {
            since: 10,
            then: AfterStop::StartNow
        }
    );
    assert_eq!(s.on(Event::HoldRequested { at: 12 }), Action::Nothing);
    assert_eq!(
        s.phase(),
        Phase::Stopping {
            since: 10,
            then: AfterStop::Hold
        }
    );
    assert_eq!(s.on(Event::Exited { at: 13 }), Action::Nothing);
    assert_eq!(s.phase(), Phase::Held);
}

#[test]
fn a_shutdown_wins_over_every_operator_wish() {
    let mut s = running();
    s.on(Event::ShutdownRequested { at: 10 });
    for event in [
        Event::RestartRequested { at: 11 },
        Event::HoldRequested { at: 12 },
        Event::ResumeRequested { at: 13 },
    ] {
        assert_eq!(s.on(event), Action::Nothing);
    }
    assert_eq!(s.on(Event::Exited { at: 14 }), Action::Exit);
    assert_eq!(s.on(Event::RestartRequested { at: 15 }), Action::Nothing);
    assert_eq!(s.phase(), Phase::Stopped);
    // A hold under way becomes a shutdown too.
    let mut s = running();
    s.on(Event::HoldRequested { at: 10 });
    assert_eq!(s.on(Event::ShutdownRequested { at: 11 }), Action::Nothing);
    assert_eq!(s.on(Event::Exited { at: 12 }), Action::Exit);
}

#[test]
fn shutdown_while_held_exits_at_once() {
    let mut s = running();
    s.on(Event::HoldRequested { at: 10 });
    s.on(Event::Exited { at: 11 });
    assert_eq!(s.on(Event::ShutdownRequested { at: 12 }), Action::Exit);
    assert_eq!(s.phase(), Phase::Stopped);
}

#[test]
fn start_is_ignored_unless_held_or_holding() {
    let mut s = running();
    assert_eq!(s.on(Event::ResumeRequested { at: 10 }), Action::Nothing);
    assert_eq!(s.phase(), Phase::Running { last: Health::Up });
}

#[test]
fn a_restart_asked_while_a_hang_stop_is_under_way_starts_at_once() {
    let policy = Policy::default();
    let mut s = running();
    let late = 1 + policy.hang_after_ms;
    assert_eq!(
        s.on(Event::Probe {
            at: late,
            health: Health::Unreachable
        }),
        Action::StopHung
    );
    assert_eq!(
        s.on(Event::RestartRequested { at: late + 1 }),
        Action::Nothing
    );
    assert_eq!(
        s.on(Event::Exited { at: late + 2 }),
        Action::StartAt { at: late + 2 }
    );
    assert_eq!(s.restarts(), 0);
}
