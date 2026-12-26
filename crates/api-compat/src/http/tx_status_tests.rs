use super::*;

#[test]
fn an_answer_of_no_use_says_why() {
    for (status, body, want) in [
        (
            500,
            r#"{"message":"busy"}"#,
            "it answered with status 500: busy",
        ),
        (200, "{}", "its answer does not read: no intent status"),
        (
            200,
            r#"{"intent_status":"CommittedSuccess"}"#,
            "its answer does not read: no committed payload",
        ),
        (
            200,
            r#"{"intent_status":"CommittedFailure","known_payloads":[{},{"state_version":7}]}"#,
            "its answer does not read: no payload hash",
        ),
    ] {
        assert_eq!(committed_in(status, body.as_bytes()).unwrap_err(), want);
    }
    let why = committed_in(200, b"<html>").unwrap_err();
    assert!(
        why.starts_with("its answer does not read: expected"),
        "{why}"
    );
}
