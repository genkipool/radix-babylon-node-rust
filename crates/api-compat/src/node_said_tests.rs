use serde_json::json;

use super::*;

fn answer(status: u16, details: &Value) -> (u16, Vec<u8>) {
    let body = json!({"message": "m", "details": details});
    (status, body.to_string().into_bytes())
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

#[test]
fn the_nodes_answers_are_told_apart() {
    let refused = |payload: bool, intent: bool| {
        json!({"type": "Rejected", "error_message": "why", "is_fresh": true,
               "is_payload_rejection_permanent": payload, "is_intent_rejection_permanent": intent})
    };
    let committed = |same: bool| json!({"type": "IntentAlreadyCommitted", "committed_as": {"is_same_transaction": same}});
    let tip = |min: Value| {
        json!({"type": "PriorityThresholdNotMet", "tip_percentage": 5,
               "min_tip_percentage_required": min})
    };
    let not_taken = |why: &str| Said::NotTaken(why.into());
    let cases = [
        (
            answer(400, &refused(true, true)),
            rejected("why", true, true),
        ),
        (
            answer(400, &refused(true, false)),
            rejected("why", true, false),
        ),
        (
            answer(400, &refused(false, false)),
            rejected("why", false, false),
        ),
        (
            answer(400, &committed(true)),
            Said::Committed { same: true },
        ),
        (
            answer(400, &committed(false)),
            Said::Committed { same: false },
        ),
        (
            answer(400, &tip(json!(7))),
            not_taken("Insufficient tip percentage of 5; min tip percentage 7"),
        ),
        (
            answer(400, &tip(Value::Null)),
            not_taken("Insufficient tip percentage of 5; min tip percentage "),
        ),
        (answer(500, &refused(true, true)), no_answer()),
        ((200, br#"{"duplicate":true}"#.to_vec()), Said::Accepted),
        ((400, b"not JSON".to_vec()), no_answer()),
    ];
    let late = Some(Duration::from_secs(4));
    for (from_node, want) in cases {
        assert_eq!(Said::of(Some(&from_node), None), want, "{from_node:?}");
        assert_eq!(Said::of(Some(&from_node), late), want, "{from_node:?}");
    }
    assert_eq!(Said::of(None, None), no_answer());
    let timed_out = not_taken("Submission to node timed-out after 4 seconds");
    assert_eq!(Said::of(None, late), timed_out);
}
