use super::*;
use crate::cost::Work;

static TURNS: Turns = Turns::new(1, Work::Reads);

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
    let stopped = on_its_own_thread((&TURNS, Duration::ZERO), || panic!("on purpose")).await;
    let stopped: Result<(), NotAsked> = stopped;
    let why = "the thread that asked it stopped".to_owned();
    assert_eq!(stopped.unwrap_err(), NotAsked::Failed(why));
    assert_eq!(
        on_its_own_thread((&TURNS, Duration::ZERO), || 7).await,
        Ok(7)
    );
}

#[tokio::test(start_paused = true)]
async fn whoever_waits_too_long_for_the_node_is_told_to_come_back() {
    static ONE: Turns = Turns::new(1, Work::Previews);
    let held = turn_at(&ONE, Duration::ZERO).await;
    let why = on_its_own_thread((&ONE, Duration::ZERO), || 7)
        .await
        .unwrap_err();
    assert_eq!(why, NotAsked::Busy);
    let answer = why.answer("no preview");
    assert_eq!(answer.status().as_u16(), 503);
    assert_eq!(answer.headers()["retry-after"], "1");
    drop(held);
    assert_eq!(on_its_own_thread((&ONE, Duration::ZERO), || 7).await, Ok(7));
    let failed = NotAsked::Failed("it is gone".into()).answer("no preview");
    assert_eq!(failed.status().as_u16(), 500);
}
