use super::*;

const ROOT: Option<Caller> = Some(Caller { uid: 0, pid: 7 });
const NODE_USER: Option<Caller> = Some(Caller { uid: 990, pid: 8 });

fn set(key: &str, value: &str) -> Request {
    Request::ConfigSet {
        key: key.to_owned(),
        value: value.to_owned(),
    }
}

#[test]
fn a_dangerous_change_needs_root_and_routine_ones_do_not() {
    for caller in [NODE_USER, None] {
        for key in ["public_http", "java.dist_dir", "admin.audit_log", "no.such"] {
            assert_eq!(
                authorize(&set(key, "x"), caller).unwrap_err().error,
                "not-root",
                "{key}"
            );
        }
        assert!(authorize(&set("metrics.enabled", "false"), caller).is_ok());
        for r in [
            Request::Status,
            Request::NodeRestart,
            Request::NodeStop,
            Request::NodeStart,
        ] {
            assert!(authorize(&r, caller).is_ok());
        }
    }
    assert!(authorize(&set("public_http", "true"), ROOT).is_ok());
}

const FILE: &str = "schema_version = 1\nnetwork = \"stokenet\"\nnode_type = \"full\"\n# kept\n";

#[test]
fn a_config_change_is_checked_and_keeps_the_file() {
    let text = prepare_config(FILE, "java.stop_grace_seconds", "90", &[]).unwrap();
    assert!(text.contains("# kept"));
    assert!(text.contains("stop_grace_seconds = 90"));
    for (key, value) in [("java.stop_grace_seconds", "\"soon\""), ("nope", "1")] {
        assert_eq!(
            prepare_config(FILE, key, value, &[]).unwrap_err().error,
            "config-refused"
        );
    }
    // The file itself was left broken by hand: the setting asked for is not to blame.
    let broken = format!("{FILE}[java\n");
    let refused = prepare_config(&broken, "java.stop_grace_seconds", "90", &[]).unwrap_err();
    assert_eq!(refused.error, "config-syntax");
    assert!(refused.reason.unwrap().starts_with("5:"));
    let env = vec![(
        "RADIXD_JAVA__STOP_GRACE_SECONDS".to_owned(),
        "30".to_owned(),
    )];
    assert_eq!(
        prepare_config(FILE, "java.stop_grace_seconds", "90", &env)
            .unwrap_err()
            .error,
        "config-hidden"
    );
}

#[test]
fn the_audit_line_says_who_what_and_how_it_ended() {
    let line = audit_line(
        1_800_000_000,
        NODE_USER,
        &set("metrics.enabled", "false"),
        "accepted",
    );
    let v: serde_json::Value = serde_json::from_str(&line).unwrap();
    assert_eq!(v["unix"], 1_800_000_000);
    assert_eq!(v["uid"], 990);
    assert_eq!(v["pid"], 8);
    assert_eq!(v["method"], "config_set");
    assert_eq!(v["key"], "metrics.enabled");
    assert_eq!(v["value"], "false");
    assert_eq!(v["outcome"], "accepted");
    let v: serde_json::Value =
        serde_json::from_str(&audit_line(1, None, &Request::NodeStop, "no-audit")).unwrap();
    assert!(v["uid"].is_null() && v["pid"].is_null());
    assert!(v.get("key").is_none());
    assert!(!line.contains('\n'));
}

#[test]
fn the_audit_record_only_grows_and_is_private() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("audit.jsonl");
    append_audit(&path, "one").unwrap();
    append_audit(&path, "two").unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "one\ntwo\n");
    let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    assert!(append_audit(&dir.path().join("missing/audit.jsonl"), "x").is_err());
}

#[test]
fn a_full_record_is_rotated_once_and_never_grows_past_twice_its_cap() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("audit.jsonl");
    let older = dir.path().join("audit.jsonl.1");
    // Lines of 10 bytes with the newline, a cap of 30: three lines per file.
    for i in 0..3 {
        append_audit_capped(&path, &format!("line-{i:04}"), 30).unwrap();
    }
    assert!(!older.exists());
    append_audit_capped(&path, "line-0003", 30).unwrap();
    assert_eq!(std::fs::read_to_string(&older).unwrap().lines().count(), 3);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "line-0003\n");
    for i in 4..100 {
        append_audit_capped(&path, &format!("line-{i:04}"), 30).unwrap();
    }
    let total = std::fs::metadata(&path).unwrap().len() + std::fs::metadata(&older).unwrap().len();
    assert!(total <= 60, "{total}");
    assert!(
        std::fs::read_to_string(&path)
            .unwrap()
            .contains("line-0099")
    );
    assert_eq!(AUDIT_MAX_BYTES, 8 * 1024 * 1024);
}

#[test]
fn a_line_longer_than_the_cap_still_starts_a_new_record() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("audit.jsonl");
    append_audit_capped(&path, &"x".repeat(40), 30).unwrap();
    assert_eq!(std::fs::metadata(&path).unwrap().len(), 41);
    assert!(!dir.path().join("audit.jsonl.1").exists());
}
