use super::*;

const END: u64 = 100;

fn state(epoch: u64) -> LedgerState {
    LedgerState {
        network: "stokenet".into(),
        state_version: 9,
        proposer_round_timestamp: "t".into(),
        epoch,
        round: 1,
    }
}

/// Transaction `n`, taken by the node.
fn accepted(n: u8) -> Tracked {
    Tracked {
        hash: Hash([n; 32]),
        end_epoch: END,
        handling: true,
        handling_reason: "still",
        payload_status: PayloadStatus::TransientlyAccepted,
        intent_status: IntentStatus::PossibleToCommit,
        first_rejection: None,
        last_rejection: None,
        submit_error: None,
    }
}

fn with(n: u8, payload: PayloadStatus, intent: IntentStatus, why: Option<&str>) -> Tracked {
    Tracked {
        payload_status: payload,
        intent_status: intent,
        first_rejection: why.map(str::to_owned),
        last_rejection: why.map(str::to_owned),
        ..accepted(n)
    }
}

fn at(epoch: u64, committed: Option<&Committed>, submitted: &[Tracked]) -> Value {
    status_answer(&state(epoch), committed, submitted, |hash| {
        format!("p{}", hash.0[0])
    })
}

fn names(of: &Value) -> [&str; 2] {
    [&of["status"], &of["intent_status"]].map(|v| v.as_str().unwrap())
}

#[test]
fn each_status_is_told_in_the_older_and_the_newer_way() {
    use {IntentStatus as I, PayloadStatus as P};
    for (payload, intent, payload_names, intent_names) in [
        (P::Unknown, I::Unknown, ["Unknown"; 2], ["Unknown"; 2]),
        (
            P::TransientlyAccepted,
            I::PossibleToCommit,
            ["Pending"; 2],
            ["Pending"; 2],
        ),
        (
            P::TransientlyRejected,
            I::LikelyButNotCertainRejection,
            ["Pending", "TemporarilyRejected"],
            ["Pending", "LikelyButNotCertainRejection"],
        ),
        (
            P::PermanentlyRejected,
            I::PermanentRejection,
            ["Rejected", "PermanentlyRejected"],
            ["Rejected", "PermanentlyRejected"],
        ),
        (
            P::ClashingCommit,
            I::CommitPending,
            ["Rejected", "PermanentlyRejected"],
            ["Pending", "CommitPendingOutcomeUnknown"],
        ),
        (
            P::CommitPending,
            I::CommitPending,
            ["Pending", "CommitPendingOutcomeUnknown"],
            ["Pending", "CommitPendingOutcomeUnknown"],
        ),
    ] {
        let told = at(1, None, &[with(1, payload, intent, None)]);
        assert_eq!(names(&told), intent_names);
        let item = &told["known_payloads"][0];
        let [status, newer] = [&item["status"], &item["payload_status"]];
        assert_eq!([status, newer], payload_names);
        let may_expire = matches!(
            intent,
            I::Unknown | I::LikelyButNotCertainRejection | I::PossibleToCommit
        );
        let expires = told.get("permanently_rejects_at_epoch");
        assert_eq!(expires, may_expire.then(|| json!(END)).as_ref());
    }
}

#[test]
fn a_pending_transaction_has_every_member_the_gateway_gives() {
    let one = Tracked {
        last_rejection: Some("b".into()),
        submit_error: Some("e".into()),
        ..with(
            1,
            PayloadStatus::TransientlyRejected,
            IntentStatus::LikelyButNotCertainRejection,
            Some("a"),
        )
    };
    let told = at(1, None, &[one]);
    let want = json!({
        "ledger_state": state(1),
        "status": "Pending",
        "intent_status": "LikelyButNotCertainRejection",
        "intent_status_description": "All known payload/s for this transaction have been temporarily rejected at their last execution. It may still be possible for this transaction to be committed to this network.",
        "known_payloads": [{
            "payload_hash": "p1",
            "status": "Pending",
            "payload_status": "TemporarilyRejected",
            "payload_status_description": "This particular payload for this transaction was rejected at its last execution. It may still be possible for this transaction payload to be committed to this network.",
            "error_message": "a",
            "latest_error_message": "b",
            "handling_status": "HandlingSubmission",
            "handling_status_reason": "still",
            "submission_error": "e",
        }],
        "permanently_rejects_at_epoch": END,
        "error_message": "b",
    });
    assert_eq!(told, want);
}

#[test]
fn the_surest_status_of_an_intents_transactions_is_the_intents() {
    use {IntentStatus as I, PayloadStatus as P};
    let rejected = || {
        with(
            1,
            P::TransientlyRejected,
            I::LikelyButNotCertainRejection,
            Some("a"),
        )
    };
    let never = || with(2, P::PermanentlyRejected, I::PermanentRejection, Some("b"));
    let clash = || with(3, P::ClashingCommit, I::CommitPending, None);
    for (submitted, want, error) in [
        (vec![rejected(), accepted(4)], "Pending", None),
        (vec![accepted(4), rejected()], "Pending", None),
        (vec![accepted(4), never()], "PermanentlyRejected", Some("b")),
        (vec![never(), accepted(4)], "PermanentlyRejected", Some("b")),
        (vec![clash(), never()], "CommitPendingOutcomeUnknown", None),
        (vec![never(), clash()], "CommitPendingOutcomeUnknown", None),
        // Of two as sure, the last one's reason.
        (
            vec![
                rejected(),
                with(
                    5,
                    P::TransientlyRejected,
                    I::LikelyButNotCertainRejection,
                    Some("c"),
                ),
            ],
            "LikelyButNotCertainRejection",
            Some("c"),
        ),
    ] {
        let told = at(1, None, &submitted);
        assert_eq!(told["intent_status"], want);
        assert_eq!(told.get("error_message"), error.map(|e| json!(e)).as_ref());
        assert_eq!(told["known_payloads"].as_array().unwrap().len(), 2);
    }
}

#[test]
fn past_its_epochs_a_transaction_is_rejected_unless_it_was_committed() {
    use {IntentStatus as I, PayloadStatus as P};
    let expired =
        format!("Transaction has expired, as its expiry epoch of {END} has been reached.");
    assert_eq!(
        at(END - 1, None, &[accepted(1)])["intent_status"],
        "Pending"
    );
    let told = at(END, None, &[accepted(1)]);
    assert_eq!(names(&told), ["Rejected", "PermanentlyRejected"]);
    assert_eq!(told["error_message"], expired);
    assert_eq!(told.get("permanently_rejects_at_epoch"), None);
    let item = &told["known_payloads"][0];
    assert_eq!(item["status"], "Rejected");
    assert_eq!(item["payload_status"], "PermanentlyRejected");
    assert_eq!(item["error_message"], expired);
    assert_eq!(item.get("latest_error_message"), None);

    let before = with(1, P::PermanentlyRejected, I::PermanentRejection, Some("a"));
    let told = at(END, None, &[before]);
    assert_eq!(told["error_message"], expired);
    let item = &told["known_payloads"][0];
    assert_eq!(item["error_message"], "a");
    assert_eq!(item["latest_error_message"], expired);

    let committed = with(1, P::CommitPending, I::CommitPending, None);
    let told = at(END, None, &[committed]);
    assert_eq!(told["intent_status"], "CommitPendingOutcomeUnknown");
    let item = &told["known_payloads"][0];
    assert_eq!(item["payload_status"], "CommitPendingOutcomeUnknown");
    assert_eq!(item.get("error_message"), None);
}

/// The shape of a mainnet answer with two payloads (recorded 2026-12-05).
#[test]
fn the_ledgers_word_goes_first_and_its_transaction_is_told_once() {
    let committed = Committed {
        version: 7,
        payload: "p1".into(),
        failure: Some("f".into()),
    };
    let other = Tracked {
        handling: false,
        handling_reason: "Concluded due to PayloadLedgerStatus of CommitPending",
        ..with(
            2,
            PayloadStatus::CommitPending,
            IntentStatus::CommitPending,
            None,
        )
    };
    let told = at(1, Some(&committed), &[accepted(1), other]);
    assert_eq!(names(&told), ["CommittedFailure"; 2]);
    assert_eq!(told["error_message"], "f");
    assert_eq!(told["committed_state_version"], 7);
    assert_eq!(told.get("permanently_rejects_at_epoch"), None);
    let payloads = told["known_payloads"].as_array().unwrap();
    let hashes: Vec<_> = payloads.iter().map(|p| &p["payload_hash"]).collect();
    assert_eq!(hashes, ["p1", "p2"]);
    assert_eq!(
        payloads[0]["handling_status_reason"],
        "The transaction is committed"
    );
    assert_eq!(payloads[1]["handling_status"], "Concluded");
    assert_eq!(payloads[1]["status"], "Pending");
}

/// The texts of the Gateway's `PendingTransactionResponseAggregator` (v1.10.7).
#[test]
fn each_status_is_described_in_the_gateways_words() {
    for (name, text) in [
        (
            "Unknown",
            "No information is known about the possible outcome of this transaction payload.",
        ),
        (
            "CommittedSuccess",
            "This particular payload for this transaction has been committed to the ledger as a success. For more information, use the /transaction/committed-details endpoint.",
        ),
        (
            "CommittedFailure",
            "This particular payload for this transaction has been committed to the ledger as a failure. For more information, use the /transaction/committed-details endpoint.",
        ),
        (
            "CommitPendingOutcomeUnknown",
            "This particular payload for this transaction has been committed to the ledger, but the Gateway is still waiting for further details about its result.",
        ),
        (
            "PermanentlyRejected",
            "This particular payload for this transaction has been permanently rejected. It is not possible for this particular transaction payload to be committed to this network.",
        ),
        (
            "TemporarilyRejected",
            "This particular payload for this transaction was rejected at its last execution. It may still be possible for this transaction payload to be committed to this network.",
        ),
        (
            "Pending",
            "This particular payload for this transaction has been accepted into a node's mempool on the network. It's possible but not certain that it will be committed to this network.",
        ),
    ] {
        assert_eq!(payload_description(name), text, "{name}");
    }
    for (name, text) in [
        (
            "Unknown",
            "No information is known about the possible outcome of this transaction.",
        ),
        (
            "CommittedSuccess",
            "This transaction has been committed to the ledger as a success. For more information, use the /transaction/committed-details endpoint.",
        ),
        (
            "CommittedFailure",
            "This transaction has been committed to the ledger as a failure. For more information, use the /transaction/committed-details endpoint.",
        ),
        (
            "CommitPendingOutcomeUnknown",
            "This transaction has been committed to the ledger, but the Gateway is still waiting for further details about its result.",
        ),
        (
            "PermanentlyRejected",
            "This transaction is permanently rejected, so can never be committed to this network.",
        ),
        (
            "Pending",
            "A payload for this transaction has been accepted into a node's mempool on the network. It's possible but not certain that it will be committed to this network.",
        ),
        (
            "LikelyButNotCertainRejection",
            "All known payload/s for this transaction have been temporarily rejected at their last execution. It may still be possible for this transaction to be committed to this network.",
        ),
    ] {
        assert_eq!(intent_description(name), text, "{name}");
    }
}

#[test]
fn only_an_object_s_null_members_are_left_out() {
    assert_eq!(given(json!({"a": null, "b": [null]})), json!({"b": [null]}));
    assert_eq!(given(json!([null])), json!([null]));
}
