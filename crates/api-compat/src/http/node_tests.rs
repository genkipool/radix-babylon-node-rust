use super::*;

static TURNS: Semaphore = Semaphore::const_new(1);

#[test]
fn a_refusal_is_told_with_its_status_and_what_the_node_says() {
    let said = br#"{"code":500,"message":"no such version"}"#;
    assert_eq!(
        refused(500, said),
        "it answered with status 500: no such version"
    );
    for silent in [&b"<html>"[..], b"[]", b"{}", br#"{"message":5}"#] {
        assert_eq!(message_in(silent), None);
        assert_eq!(refused(404, silent), "it answered with status 404");
    }
}

#[tokio::test]
async fn work_that_stops_midway_says_so_and_gives_its_turn_back() {
    let stopped = on_its_own_thread(&TURNS, || panic!("on purpose")).await;
    let stopped: Result<(), String> = stopped;
    assert_eq!(stopped.unwrap_err(), "the thread that asked it stopped");
    assert_eq!(on_its_own_thread(&TURNS, || 7).await, Ok(7));
}
