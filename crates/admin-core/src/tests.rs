use super::*;

fn status(phase: &str, health: Option<&str>) -> Status {
    Status {
        schema: SCHEMA,
        version: "0.0.1".into(),
        phase: phase.into(),
        health: health.map(str::to_owned),
        pid: Some(42),
        restarts: 0,
        uptime_seconds: 5,
        pending_restart: Vec::new(),
    }
}

#[test]
fn requests_are_read_and_anything_else_is_refused() {
    assert_eq!(parse_request(r#"{"method":"status"}"#), Ok(Request::Status));
    assert_eq!(
        parse_request(" {\"method\":\"status\"}\n"),
        Ok(Request::Status)
    );
    for bad in [
        "",
        "status",
        r#"{"method":"shutdown"}"#,
        r#"{"method":"status","x":1}"#,
    ] {
        assert_eq!(
            parse_request(bad).unwrap_err().error,
            "bad-request",
            "{bad}"
        );
    }
    let long = format!(
        r#"{{"method":"status","pad":"{}"}}"#,
        "x".repeat(MAX_REQUEST_BYTES)
    );
    assert_eq!(parse_request(&long).unwrap_err().error, "too-long");
    // The limit itself is allowed; one byte more is not.
    let base = r#"{"method":"status"}"#;
    let at_limit = format!("{base}{}", " ".repeat(MAX_REQUEST_BYTES - base.len()));
    assert_eq!(parse_request(&at_limit), Ok(Request::Status));
    assert_eq!(
        parse_request(&format!("{at_limit} ")).unwrap_err().error,
        "too-long"
    );
}

#[test]
fn a_status_round_trips_and_refusals_are_told_apart() {
    let s = status("running", Some("up"));
    assert_eq!(parse_status(&encode(&s)), Ok(s));
    assert_eq!(
        parse_status(&encode(&refuse_with("too-long"))),
        Err("too-long".into())
    );
    assert_eq!(parse_status("garbage"), Err("bad-answer".into()));
}

#[test]
fn verdicts_follow_the_plan_exit_codes() {
    assert_eq!(verdict(&status("running", Some("up"))), Verdict::Healthy);
    for (p, h) in [
        ("running", Some("syncing")),
        ("booting", None),
        ("waiting", None),
        ("running", Some("unknown")),
    ] {
        assert_eq!(verdict(&status(p, h)), Verdict::Warning, "{p} {h:?}");
    }
    for (p, h) in [
        ("running", Some("out_of_sync")),
        ("running", Some("unreachable")),
        ("stopped", None),
        ("stopping", Some("up")),
        ("held", None),
    ] {
        assert_eq!(verdict(&status(p, h)), Verdict::Critical, "{p} {h:?}");
    }
    assert_eq!(Verdict::Critical as u8, 2);
}

#[test]
fn every_phase_and_health_has_a_name() {
    let phases = [
        Phase::Waiting { start_at: 0 },
        Phase::Booting,
        Phase::Running { last: Health::Up },
        Phase::Stopping {
            since: 0,
            then: radixd_supervisor::AfterStop::Exit,
        },
        Phase::Held,
        Phase::Stopped,
    ];
    let names: Vec<&str> = phases.into_iter().map(phase_name).collect();
    assert_eq!(
        names,
        [
            "waiting", "booting", "running", "stopping", "held", "stopped"
        ]
    );
    let healths = [
        Health::Up,
        Health::Syncing,
        Health::OutOfSync,
        Health::BootingPreGenesis,
        Health::Unknown,
        Health::Unreachable,
    ];
    let names: Vec<&str> = healths.into_iter().map(health_name).collect();
    assert_eq!(
        names,
        [
            "up",
            "syncing",
            "out_of_sync",
            "booting_pre_genesis",
            "unknown",
            "unreachable"
        ]
    );
}

#[test]
fn a_setting_waiting_for_a_restart_is_a_warning_and_travels_only_when_set() {
    let mut s = status("running", Some("up"));
    assert!(!encode(&s).contains("pending_restart"));
    s.pending_restart = vec!["network".into()];
    assert_eq!(verdict(&s), Verdict::Warning);
    let line = encode(&s);
    assert!(line.contains(r#""pending_restart":["network"]"#));
    assert_eq!(parse_status(&line), Ok(s));
}
