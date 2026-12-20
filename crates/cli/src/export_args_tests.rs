use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt as _;

use super::*;

fn words(w: &[&str]) -> Vec<OsString> {
    w.iter().map(OsString::from).collect()
}

const RUN: [&str; 3] = [
    "--core-api=http://n:3333/core",
    "--network=stokenet",
    "--out=/x",
];

#[test]
fn run_takes_the_required_flags_in_any_order_with_defaults() {
    let mut w = RUN;
    w.reverse();
    assert_eq!(
        export_run_args(&words(&w)),
        Ok(ExportRun {
            core_api: "http://n:3333/core".into(),
            network: "stokenet".into(),
            out: "/x".into(),
            max_segments: u64::MAX,
            retries: 5,
        })
    );
    let mut w = RUN.to_vec();
    w.extend(["--max-segments=2", "--retries=0"]);
    let args = export_run_args(&words(&w)).unwrap();
    assert_eq!((args.max_segments, args.retries), (2, 0));
}

#[test]
fn run_refuses_anything_it_would_otherwise_ignore() {
    for extra in [
        "--max-segment=1",
        "--max-segments=x",
        "--retries=-1",
        "--out=/y",
        "--network",
        "stray",
        "-out=/x",
    ] {
        let mut w = RUN.to_vec();
        w.push(extra);
        assert_eq!(export_run_args(&words(&w)), Err("export-usage"), "{extra}");
    }
    for missing in 0..RUN.len() {
        let mut w = RUN.to_vec();
        w.remove(missing);
        assert_eq!(export_run_args(&words(&w)), Err("export-usage"));
    }
    let mut w = words(&RUN);
    w.push(OsString::from_vec(b"--retries=\xff".to_vec()));
    assert_eq!(export_run_args(&w), Err("export-usage"));
}

#[test]
fn verify_checks_against_the_node_only_with_both_its_flags() {
    let args = export_verify_args(&words(&["--out=/x"])).unwrap();
    assert_eq!(
        (args.node, args.allow_pruning, args.sample),
        (None, None, 1000)
    );
    let args = export_verify_args(&words(&[
        "--sample=7",
        "--network=stokenet",
        "--allow-pruning=/a",
        "--core-api=http://n",
        "--out=/x",
    ]))
    .unwrap();
    assert_eq!(
        args,
        ExportVerify {
            out: "/x".into(),
            node: Some(("http://n".into(), "stokenet".into())),
            allow_pruning: Some("/a".into()),
            sample: 7,
        }
    );
    let half = export_verify_args(&words(&["--out=/x", "--core-api=http://n"])).unwrap();
    assert_eq!(half.node, None);
}

#[test]
fn verify_refuses_pruning_without_the_node_and_unknown_words() {
    for w in [
        &["--out=/x", "--allow-pruning=/a"][..],
        &["--out=/x", "--allow-pruning=/a", "--network=stokenet"],
        &["--out=/x", "--allow-pruning=/a", "--core-api=http://n"],
    ] {
        assert_eq!(
            export_verify_args(&words(w)),
            Err("export-allow-needs-node")
        );
    }
    for w in [
        &[][..],
        &["--sample=1"],
        &["--out=/x", "--sample=many"],
        &["--out=/x", "--samples=1"],
        &["--out=/x", "--out=/y"],
    ] {
        assert_eq!(export_verify_args(&words(w)), Err("export-usage"), "{w:?}");
    }
}
