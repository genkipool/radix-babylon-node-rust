//! The action requests and their answers.

use super::*;

#[test]
fn every_action_reads_back_and_names_its_method() {
    for (line, request, method) in [
        (
            r#"{"method":"node_restart"}"#,
            Request::NodeRestart,
            "node_restart",
        ),
        (r#"{"method":"node_stop"}"#, Request::NodeStop, "node_stop"),
        (
            r#"{"method":"node_start"}"#,
            Request::NodeStart,
            "node_start",
        ),
        (
            r#"{"method":"config_set","key":"metrics.enabled","value":"false"}"#,
            Request::ConfigSet {
                key: "metrics.enabled".to_owned(),
                value: "false".to_owned(),
            },
            "config_set",
        ),
    ] {
        let parsed = parse_request(line).unwrap();
        assert_eq!(parsed, request);
        assert_eq!(parsed.method(), method);
        assert!(parsed.is_action());
        assert_eq!(parse_request(&encode(&parsed)).unwrap(), parsed);
    }
    assert_eq!(Request::Status.method(), "status");
    assert!(!Request::Status.is_action());
}

#[test]
fn actions_take_exactly_their_fields() {
    for bad in [
        r#"{"method":"node_stop","key":"a"}"#,
        r#"{"method":"config_set","key":"a"}"#,
        r#"{"method":"config_set","key":"a","value":"b","extra":1}"#,
        r#"{"method":"config_set","key":1,"value":"b"}"#,
        r#"{"method":"status","key":"a","value":"b"}"#,
    ] {
        assert_eq!(
            parse_request(bad).unwrap_err().error,
            "bad-request",
            "{bad}"
        );
    }
}

#[test]
fn a_done_answer_round_trips_and_refusals_are_told_apart() {
    let done = Done {
        schema: SCHEMA,
        done: "config_set".to_owned(),
        phase: "running".to_owned(),
        pending_restart: vec!["java.dist_dir".to_owned()],
    };
    assert_eq!(parse_done(&encode(&done)), Ok(done));
    let bare = r#"{"schema":1,"done":"node_stop","phase":"stopping"}"#;
    assert_eq!(
        parse_done(bare).unwrap().pending_restart,
        Vec::<String>::new()
    );
    assert_eq!(
        parse_done(&encode(&refuse_with("not-root"))),
        Err(refuse_with("not-root"))
    );
    let full = refuse_because("config-write", "disk full".to_owned());
    assert_eq!(parse_done(&encode(&full)), Err(full));
    assert_eq!(parse_done("nonsense"), Err(refuse_with("bad-answer")));
}
