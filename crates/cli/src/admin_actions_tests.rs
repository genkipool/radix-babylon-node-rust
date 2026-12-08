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
