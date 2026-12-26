use super::*;

const SECOND: Duration = Duration::from_secs(1);

#[test]
fn a_new_kind_is_told_at_once_and_then_once_a_minute_with_its_count() {
    let (faults, t0) = (Faults::new(), Instant::now());
    assert!(faults.due(t0).is_empty());
    faults.record((About::Answer, "index"), Some(&"torn"), "t1");
    let first = Fault {
        about: About::Answer,
        what: "index",
        cause: "\"torn\"".into(),
        trace_id: "t1".into(),
        count: 1,
    };
    assert_eq!(faults.due(t0), [first]);
    // Told: not again without a new one, nor before its time.
    assert!(faults.due(t0 + RETELL).is_empty());
    for trace in ["t2", "t3", "t4"] {
        faults.record((About::Answer, "index"), Some(&trace), trace);
    }
    assert!(faults.due(t0 + RETELL - SECOND).is_empty());
    let again = faults.due(t0 + RETELL);
    assert_eq!(again.len(), 1);
    // The first since the last telling, and how many.
    assert_eq!((again[0].count, again[0].trace_id.as_str()), (3, "t2"));
    assert_eq!(again[0].cause, "\"t2\"");
    faults.record((About::Answer, "index"), None, "t5");
    assert!(faults.due(t0 + RETELL + SECOND).is_empty());
}

#[test]
fn another_kind_does_not_wait_for_the_first() {
    let (faults, t0) = (Faults::new(), Instant::now());
    faults.record((About::Answer, "index"), None, "t1");
    assert_eq!(faults.due(t0).len(), 1);
    faults.record((About::Answer, "index"), None, "t2");
    faults.record((About::Answer, "node"), None, "t3");
    let due = faults.due(t0 + SECOND);
    assert_eq!(due.len(), 1);
    assert_eq!((due[0].what, due[0].cause.as_str()), ("node", ""));
}

#[test]
fn a_cause_is_one_line_of_bounded_length() {
    let faults = Faults::new();
    let long = format!("a\n<0>radixd: forged{}", "ñ".repeat(1000));
    faults.record((About::Answer, "index"), Some(&long), "t1");
    let cause = &faults.due(Instant::now())[0].cause;
    assert_eq!(cause.chars().count(), CAUSE_CHARS);
    assert!(!cause.contains('\n'), "{cause}");
}
