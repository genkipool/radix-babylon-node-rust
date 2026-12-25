use super::*;

const MIN: u64 = 60_000;

fn started(policy: Policy) -> Supervisor {
    let mut s = Supervisor::new(policy);
    assert_eq!(s.on(Event::Tick { at: 0 }), Action::StartAt { at: 0 });
    assert_eq!(s.on(Event::Started { at: 0 }), Action::Nothing);
    s
}

#[test]
fn a_booting_node_is_never_killed_however_long_it_is_silent() {
    let mut s = started(Policy::default());
    for hours in 1..=10 {
        let at = hours * 60 * MIN;
        assert_eq!(
            s.on(Event::Probe {
                at,
                health: Health::Unreachable
            }),
            Action::Nothing
        );
        assert_eq!(s.on(Event::Tick { at }), Action::Nothing);
    }
    assert_eq!(s.phase(), Phase::Booting);
}

#[test]
fn after_being_up_a_long_silence_is_a_hang_and_restarts() {
    let mut s = started(Policy::default());
    s.on(Event::Probe {
        at: MIN,
        health: Health::Up,
    });
    assert_eq!(s.phase(), Phase::Running { last: Health::Up });
    assert_eq!(
        s.on(Event::Probe {
            at: 5 * MIN,
            health: Health::Unreachable
        }),
        Action::Nothing
    );
    assert_eq!(
        s.on(Event::Probe {
            at: 11 * MIN,
            health: Health::Unreachable
        }),
        Action::StopHung
    );
    // It does not stop within the grace: killed.
    assert_eq!(
        s.on(Event::Tick {
            at: 11 * MIN + 30_000
        }),
        Action::Nothing
    );
    assert_eq!(s.on(Event::Tick { at: 12 * MIN }), Action::Kill);
    // Once gone it is started again, not shut down.
    assert!(matches!(
        s.on(Event::Exited { at: 12 * MIN }),
        Action::StartAt { .. }
    ));
}

#[test]
fn syncing_and_out_of_sync_are_reported_not_acted_on() {
    let mut s = started(Policy::default());
    s.on(Event::Probe {
        at: MIN,
        health: Health::Up,
    });
    for (i, h) in [Health::Syncing, Health::OutOfSync, Health::Unknown]
        .into_iter()
        .enumerate()
    {
        let at = (i as u64 + 2) * 30 * MIN;
        assert_eq!(s.on(Event::Probe { at, health: h }), Action::Nothing);
        assert_eq!(s.phase(), Phase::Running { last: h });
    }
}

#[test]
fn restarts_back_off_exponentially_up_to_the_cap() {
    let mut s = started(Policy::default());
    let mut at = 0;
    let mut waits = Vec::new();
    for _ in 0..8 {
        at += 1_000;
        let Action::StartAt { at: start } = s.on(Event::Exited { at }) else {
            panic!()
        };
        waits.push(start - at);
        assert_eq!(s.on(Event::Tick { at: start - 1 }), Action::Nothing);
        assert_eq!(
            s.on(Event::Tick { at: start }),
            Action::StartAt { at: start }
        );
        s.on(Event::Started { at: start });
        at = start;
    }
    assert_eq!(
        waits,
        [1_000, 2_000, 4_000, 8_000, 16_000, 32_000, 60_000, 60_000]
    );
    assert_eq!(s.restarts(), 8);
}

#[test]
fn a_stable_run_resets_the_wait() {
    let mut s = started(Policy::default());
    s.on(Event::Exited { at: 1_000 });
    s.on(Event::Started { at: 2_000 });
    s.on(Event::Exited { at: 3_000 }); // second quick failure: 2 s
    s.on(Event::Started { at: 5_000 });
    let long = 5_000 + 11 * MIN;
    assert_eq!(
        s.on(Event::Exited { at: long }),
        Action::StartAt { at: long + 1_000 }
    );
}

#[test]
fn shutdown_stops_then_kills_then_exits() {
    let mut s = started(Policy::default());
    assert_eq!(s.on(Event::ShutdownRequested { at: 10 }), Action::Stop);
    assert_eq!(s.on(Event::ShutdownRequested { at: 20 }), Action::Nothing);
    assert_eq!(s.on(Event::Tick { at: 60_010 }), Action::Kill);
    assert_eq!(s.on(Event::Exited { at: 60_020 }), Action::Exit);
    assert_eq!(s.phase(), Phase::Stopped);
    assert_eq!(s.on(Event::ShutdownRequested { at: 60_030 }), Action::Exit);
}

#[test]
fn shutdown_while_waiting_to_restart_exits_at_once() {
    let mut s = started(Policy::default());
    s.on(Event::Exited { at: 5 });
    assert_eq!(s.on(Event::ShutdownRequested { at: 6 }), Action::Exit);
}

#[test]
fn shutdown_during_a_hang_restart_becomes_a_shutdown() {
    let mut s = started(Policy::default());
    s.on(Event::Probe {
        at: MIN,
        health: Health::Up,
    });
    assert_eq!(
        s.on(Event::Probe {
            at: 20 * MIN,
            health: Health::Unreachable
        }),
        Action::StopHung
    );
    assert_eq!(
        s.on(Event::ShutdownRequested { at: 20 * MIN + 1 }),
        Action::Nothing
    );
    assert_eq!(s.on(Event::Exited { at: 20 * MIN + 2 }), Action::Exit);
}

#[test]
fn health_bodies_are_read() {
    assert_eq!(
        health_status(r#"{"status":"NEW","detail":"x"}"#).as_deref(),
        Some("NEW")
    );
    assert_eq!(health_status(r#"{"status":1}"#), None);
    assert_eq!(parse_health(r#"{"status":"UP","detail":"x"}"#), Health::Up);
    assert_eq!(parse_health(r#"{"status":"SYNCING"}"#), Health::Syncing);
    assert_eq!(
        parse_health(r#"{"status":"OUT_OF_SYNC"}"#),
        Health::OutOfSync
    );
    assert_eq!(
        parse_health(r#"{"status":"BOOTING_PRE_GENESIS"}"#),
        Health::BootingPreGenesis
    );
    assert_eq!(parse_health(r#"{"status":"NEW_THING"}"#), Health::Unknown);
    assert_eq!(parse_health("<html>"), Health::Unknown);
}

#[test]
fn env_files_read_like_systemd() {
    let text = "# comment\n; also\n\nexport A=1\nJAVA_OPTS=\"-Xmx2g -Dx=y\"\nB='q'\nC=48 # not a comment\n";
    assert_eq!(
        parse_env_file(text).unwrap(),
        vec![
            ("A".into(), "1".into()),
            ("JAVA_OPTS".into(), "-Xmx2g -Dx=y".into()),
            ("B".into(), "q".into()),
            ("C".into(), "48 # not a comment".into()),
        ]
    );
    assert_eq!(
        parse_env_file("no equals").unwrap_err(),
        EnvFileError { line: 1 }
    );
    assert_eq!(
        parse_env_file("ok=1\n9BAD=1").unwrap_err(),
        EnvFileError { line: 2 }
    );
    assert_eq!(parse_env_file("=1").unwrap_err(), EnvFileError { line: 1 });
    assert_eq!(
        parse_env_file("A=\"open").unwrap_err(),
        EnvFileError { line: 1 }
    );
}

#[test]
fn a_reloaded_stop_grace_applies_to_the_next_stop() {
    let mut s = started(Policy::default());
    s.set_stop_grace_ms(5_000);
    assert_eq!(s.on(Event::ShutdownRequested { at: 10 }), Action::Stop);
    assert_eq!(s.on(Event::Tick { at: 5_000 }), Action::Nothing);
    assert_eq!(s.on(Event::Tick { at: 5_010 }), Action::Kill);
}
