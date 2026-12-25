use serde_json::json;

use super::*;

const END: u64 = 100;

fn hash(n: u8) -> Hash {
    Hash([n; 32])
}

/// One transaction, just come.
fn one() -> (Submissions, Instant) {
    let (all, now) = (Submissions::default(), Instant::now());
    assert!(all.add(hash(1), b"tx", END, now));
    (all, now)
}

fn answer(status: u16, details: &Value) -> (u16, Vec<u8>) {
    let body = json!({"message": "m", "details": details});
    (status, body.to_string().into_bytes())
}

#[test]
fn it_is_asked_again_after_ten_seconds_twice_that_each_time_and_five_times_in_all() {
    let (all, came) = one();
    let mut now = came;
    let mut at = Vec::new();
    loop {
        let payload = all.attempt(&hash(1), now, Some(END - 1)).unwrap();
        assert_eq!(&payload[..], b"tx");
        at.push((now - came).as_secs());
        match all.said(&hash(1), Said::AskAgain, now) {
            Some(next) => now = next,
            None => {
                let held = all.known().bytes;
                assert_eq!((at.len(), held), (5, 0), "let go at the last answer");
                break;
            }
        }
    }
    assert_eq!(all.known().bytes, 0);
    assert_eq!(at, [0, 10, 30, 70, 150]);
    assert_eq!(all.known().bytes, 0);
    assert_eq!(all.attempt(&hash(1), now, None), None);
}

#[test]
fn it_is_known_from_then_on() {
    let (all, now) = one();
    assert!(!all.add(hash(1), b"tx", END, now));
    assert_eq!(all.known().bytes, 2);
    assert_eq!(all.said(&hash(1), Said::Committed, now), None);
    assert!(!all.add(hash(1), b"tx", END, now));
}

#[test]
fn it_is_not_asked_again_once_its_epochs_or_five_minutes_are_over() {
    let (all, now) = one();
    assert!(all.attempt(&hash(1), now, Some(END - 1)).is_some());
    assert_eq!(all.attempt(&hash(1), now, Some(END)), None);
    assert_eq!(all.known().bytes, 0);

    let (all, now) = one();
    let last = now + GIVE_UP_AFTER;
    assert!(all.attempt(&hash(1), last, None).is_some());
    let late = last + Duration::from_millis(1);
    assert_eq!(all.attempt(&hash(1), late, None), None);
}

#[test]
fn a_final_answer_ends_it() {
    for (said, why) in [
        (Said::Committed, None),
        (Said::Never("bad".into()), Some("bad".to_owned())),
    ] {
        let (all, now) = one();
        assert!(all.attempt(&hash(1), now, None).is_some());
        assert_eq!(all.said(&hash(1), said, now), None);
        assert_eq!(all.never(&hash(1)), why);
        assert_eq!(all.known().bytes, 0);
    }
}

#[test]
fn the_nodes_answers_are_told_apart() {
    let refused = |permanent: bool| json!({"type": "Rejected", "error_message": "why", "is_payload_rejection_permanent": permanent});
    let cases = [
        (answer(400, &refused(true)), Said::Never("why".into())),
        (answer(400, &refused(false)), Said::AskAgain),
        (
            answer(400, &json!({"type": "IntentAlreadyCommitted"})),
            Said::Committed,
        ),
        (
            answer(400, &json!({"type": "PriorityThresholdNotMet"})),
            Said::AskAgain,
        ),
        (answer(500, &refused(true)), Said::AskAgain),
        ((200, br#"{"duplicate":true}"#.to_vec()), Said::AskAgain),
        ((400, b"not JSON".to_vec()), Said::AskAgain),
    ];
    for (from_node, want) in cases {
        assert_eq!(Said::of(Some(&from_node)), want, "{from_node:?}");
    }
    assert_eq!(Said::of(None), Said::AskAgain);
}

#[test]
fn past_the_most_known_the_oldest_is_forgotten() {
    let (all, now) = (Submissions::with_limits(2, 1000), Instant::now());
    for n in 1..=3 {
        assert!(all.add(hash(n), b"tx", END, now));
    }
    assert_eq!(all.known().by_hash.len(), 2);
    assert_eq!(all.known().bytes, 4);
    assert_eq!(all.attempt(&hash(1), now, None), None);
    assert_eq!(all.said(&hash(1), Said::AskAgain, now), None);
    assert!(all.add(hash(1), b"tx", END, now));
}

#[test]
fn past_the_most_bytes_the_oldest_are_known_but_not_asked_again() {
    let (all, now) = (Submissions::with_limits(10, 4), Instant::now());
    assert!(all.add(hash(1), b"tx", END, now));
    assert!(all.add(hash(2), b"tx", END, now));
    assert!(all.attempt(&hash(1), now, None).is_some());
    assert!(all.add(hash(3), b"txt", END, now));
    assert_eq!(all.known().bytes, 3);
    assert_eq!(all.said(&hash(1), Said::AskAgain, now), None);
    assert_eq!(all.attempt(&hash(2), now, None), None);
    assert!(!all.add(hash(2), b"tx", END, now));
    assert!(all.attempt(&hash(3), now, None).is_some());
}

#[test]
fn it_holds_up_to_64_mib_of_transactions_for_five_minutes() {
    assert_eq!(Submissions::default().limits, (10_000, 67_108_864));
    assert_eq!(GIVE_UP_AFTER.as_secs(), 300);
}
