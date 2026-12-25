use radixd_i18n::Lang;

use crate::tests::{FULL, FakeHost, argv, catalog};
use crate::*;

fn answer(phase: &str, health: &str) -> String {
    format!(
        r#"{{"schema":1,"version":"0.0.1","phase":"{phase}","health":{health},"pid":7,"restarts":2,"uptime_seconds":600}}"#
    )
}

fn status(host: &FakeHost, words: &[&str]) -> Outcome {
    run(argv(words), vec![], &catalog(Lang::En), host)
}

#[test]
fn status_shows_the_state_and_exits_by_verdict() {
    let mut host = FakeHost::of(FULL);
    host.answer = Ok(answer("running", r#""up""#));
    let out = status(&host, &["b", "status", "f"]);
    assert_eq!(out.code, exit::OK);
    assert!(
        out.stdout.contains("is running") && out.stdout.contains("up to date"),
        "{}",
        out.stdout
    );
    assert!(out.stdout.contains("Process: 7") && out.stdout.contains("Restarts: 2 in 10 min"));

    host.answer = Ok(answer("booting", "null"));
    let out = status(&host, &["b", "status", "f"]);
    assert_eq!(out.code, exit::WARNING);
    assert!(out.stdout.contains("is starting") && !out.stdout.contains("Health"));

    host.answer = Ok(answer("running", r#""out_of_sync""#));
    assert_eq!(status(&host, &["b", "status", "f"]).code, exit::CRITICAL);
}

#[test]
fn status_json_is_the_versioned_answer() {
    let mut host = FakeHost::of(FULL);
    host.answer = Ok(answer("running", r#""syncing""#));
    let out = status(&host, &["b", "status", "--json", "f"]);
    assert_eq!(out.code, exit::WARNING);
    let v: serde_json::Value = serde_json::from_str(&out.stdout).unwrap();
    assert_eq!(v["schema"], 1);
    assert_eq!(v["health"], "syncing");
    // `--json` may come after the path too.
    assert_eq!(
        status(&host, &["b", "status", "f", "--json"]).stdout,
        out.stdout
    );
}

#[test]
fn status_when_the_service_cannot_be_asked() {
    let mut host = FakeHost::of(FULL);
    for (err, words) in [
        (AskError::NotRunning, "not running"),
        (AskError::PermissionDenied, "Not allowed"),
        (AskError::NoAnswer, "did not answer"),
    ] {
        host.answer = Err(err);
        let out = status(&host, &["b", "status", "f"]);
        assert_eq!(out.code, exit::CRITICAL);
        assert!(
            out.stderr.contains(words) && out.stderr.contains("/run/radixd/admin.sock"),
            "{}",
            out.stderr
        );
    }
    host.answer = Ok(r#"{"schema":1,"error":"too-long"}"#.to_owned());
    let out = status(&host, &["b", "status", "f"]);
    assert!(
        out.stderr.contains("refused the request (too-long)"),
        "{}",
        out.stderr
    );
    // The default paths and a missing configuration.
    assert_eq!(status(&host, &["b", "status"]).code, exit::CRITICAL);
    assert_eq!(
        status(&host, &["b", "status", "--json"]).code,
        exit::CRITICAL
    );
}
