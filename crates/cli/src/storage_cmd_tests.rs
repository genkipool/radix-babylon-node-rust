use radixd_i18n::Lang;

use super::*;
use crate::tests::{FakeHost, argv, catalog};

const NOW: u64 = 1_800_000_000;

/// A node whose ledger is in /srv/data, with the given pruner status (if any).
fn host(env: &str, status_at: &str, status: Option<&str>) -> FakeHost {
    let mut h = FakeHost::new();
    h.now = NOW;
    let put = |p: &str, t: &str| h.files.borrow_mut().insert(p.into(), Ok(t.into()));
    put(
        "/etc/radixd/radixd.toml",
        "schema_version = 1\nnetwork = \"stokenet\"\nnode_type = \"full\"\n[java]\n\
         config_file = \"/srv/node.config\"\nenvironment_file = \"/srv/environment\"\n",
    );
    put("/srv/node.config", "db.location=/srv/data/\n");
    put("/srv/environment", env);
    if let Some(s) = status {
        put(status_at, s);
    }
    h.free
        .borrow_mut()
        .insert("/srv/data/".into(), 250_000_000_000);
    h
}

fn status(first: u64, floor: &str, allowed: &str, age: u64) -> String {
    format!(
        "{{\"schema\":1,\"keep_epochs\":8784,\"first_kept_version\":{first},\"floor\":{floor},\
         \"allowed\":{allowed},\"last_prune\":{{\"transactions\":801,\"ms\":303,\"unix\":{}}},\
         \"updated_unix\":{}}}",
        NOW - age - 60,
        NOW - age
    )
}

fn run(h: &FakeHost, lang: Lang, extra: &[&str]) -> Outcome {
    let mut args = vec!["b", "storage", "status"];
    args.extend_from_slice(extra);
    crate::run(argv(&args), vec![], &catalog(lang), h)
}

#[test]
fn the_status_file_follows_the_permission_file_or_sits_in_the_ledger() {
    assert_eq!(
        status_file(Some("/d/"), None).as_deref(),
        Some("/d/history_pruning_status.json")
    );
    let env = "X=1\nRADIXDLT_HISTORY_PRUNING_ALLOWED_FILE=\"/var/lib/radixd/allowed\"\n";
    assert_eq!(
        status_file(Some("/d"), Some(env)).as_deref(),
        Some("/var/lib/radixd/history_pruning_status.json")
    );
    // A bare file name has no directory: the ledger's is used.
    assert_eq!(
        status_file(
            Some("/d"),
            Some("RADIXDLT_HISTORY_PRUNING_ALLOWED_FILE=allowed\n")
        )
        .as_deref(),
        Some("/d/history_pruning_status.json")
    );
    assert_eq!(status_file(None, None), None);
}

#[test]
fn pruning_progress_is_told_in_words_and_in_json() {
    let h = host(
        "",
        "/srv/data/state_manager/history_pruning_status.json",
        Some(&status(1000, "5000", "4000", 120)),
    );
    let out = run(&h, Lang::En, &[]);
    assert_eq!(out.code, exit::OK, "{}", out.stdout);
    for text in [
        "Ledger at /srv/data/: 250 GB free.",
        "keeps 8784 epochs; history is kept from version 1000.",
        "3000 versions left to prune, up to version 4000.",
        "Last pruning 3 min ago: 801 transactions in 303 ms.",
    ] {
        assert!(out.stdout.contains(text), "missing {text}:\n{}", out.stdout);
    }
    let out = run(&h, Lang::Es, &["--json", "/etc/radixd/radixd.toml"]);
    let v: Value = serde_json::from_str(&out.stdout).unwrap();
    assert_eq!(v["pruning"]["allowed"], 4000);
    assert_eq!(v["free_bytes"], 250_000_000_000_u64);
    let out = run(&h, Lang::Es, &["/etc/radixd/radixd.toml"]);
    assert!(
        out.stdout.contains("Quedan 3000 versiones por podar"),
        "{}",
        out.stdout
    );
    assert_eq!(run(&h, Lang::En, &["--json"]).code, exit::OK);
}

#[test]
fn each_pruning_state_has_its_sentence_and_a_stopped_pruner_warns() {
    let cases = [
        (status(1000, "5000", "null", 60), "waits for permission"),
        (
            status(1000, "null", "9000", 60),
            "younger than the kept window",
        ),
        (status(5000, "5000", "9000", 60), "Up to date"),
    ];
    for (s, text) in cases {
        let h = host(
            "",
            "/srv/data/state_manager/history_pruning_status.json",
            Some(&s),
        );
        let out = run(&h, Lang::En, &[]);
        assert!(out.stdout.contains(text), "missing {text}:\n{}", out.stdout);
    }
    let old = host(
        "",
        "/srv/data/state_manager/history_pruning_status.json",
        Some(&status(1000, "5000", "5000", 3600)),
    );
    let out = run(&old, Lang::En, &[]);
    assert_eq!(out.code, exit::WARNING);
    assert!(out.stdout.contains("last ran 60 min ago"), "{}", out.stdout);
    // Nothing pruned yet since the node started.
    let fresh = host(
        "",
        "/srv/data/state_manager/history_pruning_status.json",
        Some(&status(1000, "5000", "null", 0).replace(
            &format!("{{\"transactions\":801,\"ms\":303,\"unix\":{}}}", NOW - 60),
            "null",
        )),
    );
    let out = run(&fresh, Lang::Es, &[]);
    assert!(
        out.stdout.contains("Nada podado desde que arrancó"),
        "{}",
        out.stdout
    );
    assert_eq!(out.code, exit::OK);
}

#[test]
fn no_status_unknown_space_or_no_ledger_are_said_plainly() {
    // The permission file moved: the status is looked for next to it, and is not there.
    let env = "RADIXDLT_HISTORY_PRUNING_ALLOWED_FILE=/p/allowed\n";
    let h = host(
        env,
        "/srv/data/state_manager/history_pruning_status.json",
        Some(&status(1, "2", "3", 0)),
    );
    let out = run(&h, Lang::En, &[]);
    assert!(
        out.stdout
            .contains("no status at /p/history_pruning_status.json"),
        "{}",
        out.stdout
    );
    // A file of another schema is not read.
    let h = host(
        "",
        "/srv/data/state_manager/history_pruning_status.json",
        Some("{\"schema\":2}"),
    );
    assert!(run(&h, Lang::En, &[]).stdout.contains("Pruning is off"));
    let h = host("", "/x", None);
    h.free.borrow_mut().clear();
    assert!(
        run(&h, Lang::En, &[])
            .stdout
            .contains("Could not tell how much space")
    );
    let h = host("", "/x", None);
    h.files
        .borrow_mut()
        .insert("/srv/node.config".into(), Ok(String::new()));
    let out = run(&h, Lang::En, &[]);
    assert!(
        out.stdout.contains("does not say where the ledger is"),
        "{}",
        out.stdout
    );
    assert!(out.stdout.contains("no status at -"), "{}", out.stdout);
    let out = crate::run(
        argv(&["b", "storage", "status", "/nope.toml"]),
        vec![],
        &catalog(Lang::En),
        &FakeHost::new(),
    );
    assert_eq!(out.code, exit::CRITICAL);
}
