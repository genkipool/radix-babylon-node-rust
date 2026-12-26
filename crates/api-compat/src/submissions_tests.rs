use super::*;

const END: u64 = 100;

fn hash(n: u8) -> Hash {
    Hash([n; 32])
}

/// The transaction `n`, of an intent of its own.
fn of(n: u8) -> Submitted {
    Submitted {
        hash: hash(n),
        intent: hash(100 + n),
        end_epoch: END,
    }
}

fn no_answer() -> Said {
    Said::NotTaken("Unknown error".into())
}

fn rejected(why: &str, payload_forever: bool, intent_forever: bool) -> Said {
    Said::Rejected {
        why: why.into(),
        payload_forever,
        intent_forever,
    }
}

/// What is known of transaction `n`.
fn tracked(all: &Submissions, n: u8) -> Tracked {
    all.of_intent(&hash(100 + n)).remove(0)
}

/// One transaction, just come.
fn one() -> (Submissions, Instant) {
    let (all, now) = (Submissions::default(), Instant::now());
    assert!(all.add(of(1), b"tx", now));
    (all, now)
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
        match all.said(&hash(1), no_answer(), now, None) {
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
    assert!(!all.add(of(1), b"tx", now));
    assert_eq!(all.known().bytes, 2);
    assert_eq!(
        all.said(&hash(1), Said::Committed { same: true }, now, None),
        None
    );
    assert!(!all.add(of(1), b"tx", now));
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
        (Said::Committed { same: true }, None),
        (Said::Committed { same: false }, None),
        (rejected("bad", true, false), Some("bad".to_owned())),
    ] {
        let (all, now) = one();
        assert!(all.attempt(&hash(1), now, None).is_some());
        assert_eq!(all.said(&hash(1), said, now, None), None);
        assert_eq!(all.never(&hash(1)), why);
        assert_eq!(all.known().bytes, 0);
    }
}

/// `PendingTransactionLedgerDetails.HandleSubmissionResult`, the answers one after another.
#[test]
fn a_status_gives_way_only_to_one_as_sure() {
    use {IntentStatus as I, PayloadStatus as P};
    let accepted = || Said::Accepted;
    for (said, payload, intent) in [
        (vec![], P::Unknown, I::Unknown),
        (vec![no_answer()], P::Unknown, I::Unknown),
        (
            vec![accepted(), no_answer()],
            P::TransientlyAccepted,
            I::PossibleToCommit,
        ),
        (
            vec![accepted(), rejected("a", false, false)],
            P::TransientlyRejected,
            I::LikelyButNotCertainRejection,
        ),
        (
            vec![rejected("a", false, false), accepted()],
            P::TransientlyAccepted,
            I::PossibleToCommit,
        ),
        (
            vec![rejected("a", true, true), accepted()],
            P::PermanentlyRejected,
            I::PermanentRejection,
        ),
        (
            vec![rejected("a", true, false)],
            P::PermanentlyRejected,
            I::LikelyButNotCertainRejection,
        ),
        (
            vec![rejected("a", true, true), Said::Committed { same: false }],
            P::ClashingCommit,
            I::CommitPending,
        ),
        (
            vec![Said::Committed { same: true }, rejected("a", true, true)],
            P::CommitPending,
            I::CommitPending,
        ),
    ] {
        let mut one = Tracked::new(hash(1), END);
        for said in said.clone() {
            one.take_in(said);
        }
        assert_eq!(
            (one.payload_status, one.intent_status),
            (payload, intent),
            "{said:?}"
        );
    }
}

#[test]
fn the_first_and_last_reasons_and_the_first_failure_are_kept() {
    let mut one = Tracked::new(hash(1), END);
    for said in [
        no_answer(),
        rejected("a", false, false),
        rejected("b", false, false),
        Said::NotTaken("later".into()),
        rejected("c", false, false),
    ] {
        one.take_in(said);
    }
    assert_eq!(one.first_rejection.as_deref(), Some("a"));
    assert_eq!(one.last_rejection.as_deref(), Some("c"));
    assert_eq!(one.submit_error.as_deref(), Some("Unknown error"));
    assert_eq!(one.texts(), "a".len() + "c".len() + "Unknown error".len());
}

#[test]
fn why_it_is_or_is_not_given_to_the_node_again_is_told() {
    let still = "Submitting to the network due to being submitted to Gateway";
    let status = "Concluded due to PayloadLedgerStatus of ";
    for (said, epoch, handling, why) in [
        (Said::Accepted, END - 1, true, still.to_owned()),
        (rejected("a", false, true), END - 1, true, still.to_owned()),
        (
            Said::Accepted,
            END,
            false,
            "Concluded due to its end epoch being reached".to_owned(),
        ),
        (
            rejected("a", true, true),
            END,
            false,
            format!("{status}PermanentlyRejected"),
        ),
        (
            Said::Committed { same: true },
            1,
            false,
            format!("{status}CommitPending"),
        ),
        (
            Said::Committed { same: false },
            1,
            false,
            format!("{status}ClashingCommit"),
        ),
    ] {
        let (all, now) = one();
        assert!(all.attempt(&hash(1), now, Some(1)).is_some());
        let next = all.said(&hash(1), said, now, Some(epoch));
        assert_eq!(next.is_some(), handling, "{why}");
        let known = tracked(&all, 1);
        assert_eq!((known.handling, known.handling_reason), (handling, &*why));
    }

    let (all, now) = one();
    for _ in 0..ATTEMPTS {
        assert!(tracked(&all, 1).handling);
        assert!(all.attempt(&hash(1), now, None).is_some());
        all.said(&hash(1), Said::Accepted, now, None);
    }
    let known = tracked(&all, 1);
    assert!(!known.handling);
    assert_eq!(
        known.handling_reason,
        "Concluded due to exceeding max submission to node count"
    );

    let (all, now) = one();
    let late = now + GIVE_UP_AFTER + Duration::from_millis(1);
    assert_eq!(all.attempt(&hash(1), late, None), None);
    assert_eq!(
        tracked(&all, 1).handling_reason,
        "Concluded due to exceeding max time since submission to the Gateway"
    );
}

#[test]
fn an_intents_transactions_are_found_in_the_order_they_came() {
    let (all, now) = (Submissions::with_limits(2, 1000), Instant::now());
    let same = |n| Submitted {
        intent: hash(200),
        ..of(n)
    };
    let found = |all: &Submissions| -> Vec<_> {
        let known = all.of_intent(&hash(200));
        known.iter().map(|t| t.hash).collect()
    };
    for n in [2, 1] {
        assert!(all.add(same(n), b"tx", now));
    }
    assert_eq!(found(&all), [hash(2), hash(1)]);
    assert!(all.add(of(3), b"tx", now));
    assert_eq!(found(&all), [hash(1)], "the oldest is forgotten");
    assert!(all.add(of(4), b"tx", now));
    assert!(found(&all).is_empty());
    assert_eq!(all.known().by_intent.len(), 2);
}

#[test]
fn past_the_most_bytes_of_what_the_node_said_the_oldest_is_forgotten() {
    let (all, now) = (Submissions::with_limits(10, 10), Instant::now());
    for n in 1..=2 {
        assert!(all.add(of(n), b"tx", now));
        assert!(all.attempt(&hash(n), now, None).is_some());
    }
    let next = all.said(&hash(1), rejected("12345", false, false), now, None);
    assert!(next.is_some());
    assert_eq!(all.known().texts, 10, "as the first and the last reason");
    let next = all.said(&hash(2), rejected("1", false, false), now, None);
    assert!(next.is_some());
    assert!(all.of_intent(&hash(101)).is_empty());
    let known = all.known();
    assert_eq!((known.texts, known.bytes, known.order.len()), (2, 2, 1));
}

#[test]
fn past_the_most_known_the_oldest_is_forgotten() {
    let (all, now) = (Submissions::with_limits(2, 1000), Instant::now());
    for n in 1..=3 {
        assert!(all.add(of(n), b"tx", now));
    }
    assert_eq!(all.known().by_hash.len(), 2);
    assert_eq!(all.known().bytes, 4);
    assert_eq!(all.attempt(&hash(1), now, None), None);
    assert_eq!(all.said(&hash(1), no_answer(), now, None), None);
    assert!(all.add(of(1), b"tx", now));
}

#[test]
fn past_the_most_bytes_the_oldest_are_known_but_not_asked_again() {
    let (all, now) = (Submissions::with_limits(10, 4), Instant::now());
    assert!(all.add(of(1), b"tx", now));
    assert!(all.add(of(2), b"tx", now));
    assert!(all.attempt(&hash(1), now, None).is_some());
    assert!(all.add(of(3), b"txt", now));
    assert_eq!(all.known().bytes, 3);
    assert_eq!(all.said(&hash(1), no_answer(), now, None), None);
    assert_eq!(all.attempt(&hash(2), now, None), None);
    assert_eq!(
        tracked(&all, 2).handling_reason,
        "Concluded due to too many transactions being submitted"
    );
    assert!(all.attempt(&hash(3), now, None).is_some());
}

#[test]
fn one_given_up_on_is_taken_anew_when_it_comes_again() {
    let (all, came) = one();
    for _ in 0..ATTEMPTS {
        assert!(!all.add(of(1), b"tx", came), "still being submitted");
        assert!(all.attempt(&hash(1), came, None).is_some());
        all.said(&hash(1), no_answer(), came, None);
    }
    assert!(!tracked(&all, 1).handling);

    let again = came + GIVE_UP_AFTER * 2;
    assert!(all.add(of(1), b"tx", again));
    let known = tracked(&all, 1);
    assert_eq!(
        (known.handling, known.handling_reason),
        (true, Tracked::new(hash(1), END).handling_reason)
    );
    assert_eq!(known.submit_error.as_deref(), Some("Unknown error"));
    {
        let held = all.known();
        assert_eq!((held.bytes, held.order.len()), (2, 1));
    }
    assert!(!all.add(of(1), b"tx", again), "only once");
    assert!(all.attempt(&hash(1), again, None).is_some());
    let next = all.said(&hash(1), no_answer(), again, None);
    assert_eq!(next, Some(again + FIRST_WAIT), "the waits start anew");
}

#[test]
fn one_dropped_for_room_goes_on_in_its_own_attempts_when_it_comes_again() {
    let (all, now) = (Submissions::with_limits(10, 4), Instant::now());
    assert!(all.add(of(1), b"tx", now));
    assert!(all.attempt(&hash(1), now, None).is_some());
    assert!(all.add(of(2), b"txt", now));
    assert!(!tracked(&all, 1).handling);
    // Its attempts have not ended yet: a second series of them would be one too many.
    assert!(!all.add(of(1), b"tx", now));
    assert!(tracked(&all, 1).handling);
    assert!(!tracked(&all, 2).handling, "now the oldest");
    let next = all.said(&hash(1), Said::Accepted, now, None);
    assert!(next.is_some());
    assert!(all.attempt(&hash(1), now, None).is_some());
    // Once they have, there is a new one.
    assert_eq!(all.attempt(&hash(2), now, None), None);
    assert!(all.add(of(2), b"txt", now));
}

#[test]
fn it_holds_up_to_64_mib_of_transactions_for_five_minutes() {
    assert_eq!(Submissions::default().limits, (10_000, 67_108_864));
    assert_eq!(GIVE_UP_AFTER.as_secs(), 300);
}

#[test]
fn the_bytes_of_what_the_node_said_are_counted_anew_at_each_answer() {
    let (all, now) = one();
    for (why, held) in [("123", 6), ("12345", 8), ("1", 4)] {
        assert!(all.attempt(&hash(1), now, None).is_some());
        let said = rejected(why, false, false);
        assert!(all.said(&hash(1), said, now, None).is_some());
        assert_eq!(all.known().texts, held, "the first reason and {why}");
    }
}

#[test]
fn stopping_or_forgetting_one_that_is_not_known_changes_nothing() {
    let (all, _) = one();
    {
        let mut known = all.known();
        known.stop(&hash(9), "never came");
        known.forget(&hash(9));
        assert_eq!((known.bytes, known.by_hash.len()), (2, 1));
        known.forget(&hash(1));
        let left = (known.by_hash.len(), known.by_intent.len());
        assert_eq!((known.bytes, left), (0, (0, 0)));
    }
}
