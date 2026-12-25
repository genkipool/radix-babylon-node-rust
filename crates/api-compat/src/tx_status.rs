//! What `/transaction/status` answers: the ledger's word on a transaction intent and what is
//! known of the transactions submitted for it, brought together as the Gateway's
//! `PendingTransactionResponseAggregator` does. No I/O here.

use radix_common::crypto::Hash;
use serde_json::{Map, Value, json};

use crate::model::LedgerState;
use crate::node_said::{IntentStatus, PayloadStatus};
use crate::submissions::Tracked;

/// The transaction an intent was committed in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Committed {
    pub(crate) version: u64,
    /// Its hash, as written on this network.
    pub(crate) payload: String,
    /// Why it failed, when it did.
    pub(crate) failure: Option<String>,
}

impl Committed {
    const fn status(&self) -> &'static str {
        match self.failure {
            None => "CommittedSuccess",
            Some(_) => "CommittedFailure",
        }
    }
}

/// `AggregationPriorityAcrossKnownPayloads`.
const fn priority(status: IntentStatus) -> u8 {
    match status {
        IntentStatus::Unknown => 0,
        IntentStatus::LikelyButNotCertainRejection => 1,
        IntentStatus::PossibleToCommit => 2,
        IntentStatus::PermanentRejection => 3,
        IntentStatus::CommitPending => 4,
    }
}

/// The API's name of an intent's status.
const fn intent_name(status: IntentStatus) -> &'static str {
    match status {
        IntentStatus::Unknown => "Unknown",
        IntentStatus::LikelyButNotCertainRejection => "LikelyButNotCertainRejection",
        IntentStatus::PossibleToCommit => "Pending",
        IntentStatus::PermanentRejection => "PermanentlyRejected",
        IntentStatus::CommitPending => "CommitPendingOutcomeUnknown",
    }
}

/// The API's name of a transaction's status.
const fn payload_name(status: PayloadStatus) -> &'static str {
    match status {
        PayloadStatus::Unknown => "Unknown",
        PayloadStatus::TransientlyAccepted => "Pending",
        PayloadStatus::TransientlyRejected => "TemporarilyRejected",
        PayloadStatus::PermanentlyRejected | PayloadStatus::ClashingCommit => "PermanentlyRejected",
        PayloadStatus::CommitPending => "CommitPendingOutcomeUnknown",
    }
}

/// The older `status` a newer one is also given as.
fn legacy(name: &str) -> &str {
    match name {
        "PermanentlyRejected" => "Rejected",
        "CommitPendingOutcomeUnknown" | "TemporarilyRejected" | "LikelyButNotCertainRejection" => {
            "Pending"
        }
        same => same,
    }
}

fn payload_description(name: &str) -> &'static str {
    match name {
        "CommittedSuccess" => {
            "This particular payload for this transaction has been committed to the ledger as a success. For more information, use the /transaction/committed-details endpoint."
        }
        "CommittedFailure" => {
            "This particular payload for this transaction has been committed to the ledger as a failure. For more information, use the /transaction/committed-details endpoint."
        }
        "CommitPendingOutcomeUnknown" => {
            "This particular payload for this transaction has been committed to the ledger, but the Gateway is still waiting for further details about its result."
        }
        "PermanentlyRejected" => {
            "This particular payload for this transaction has been permanently rejected. It is not possible for this particular transaction payload to be committed to this network."
        }
        "TemporarilyRejected" => {
            "This particular payload for this transaction was rejected at its last execution. It may still be possible for this transaction payload to be committed to this network."
        }
        "Pending" => {
            "This particular payload for this transaction has been accepted into a node's mempool on the network. It's possible but not certain that it will be committed to this network."
        }
        _ => "No information is known about the possible outcome of this transaction payload.",
    }
}

fn intent_description(name: &str) -> &'static str {
    match name {
        "CommittedSuccess" => {
            "This transaction has been committed to the ledger as a success. For more information, use the /transaction/committed-details endpoint."
        }
        "CommittedFailure" => {
            "This transaction has been committed to the ledger as a failure. For more information, use the /transaction/committed-details endpoint."
        }
        "CommitPendingOutcomeUnknown" => {
            "This transaction has been committed to the ledger, but the Gateway is still waiting for further details about its result."
        }
        "PermanentlyRejected" => {
            "This transaction is permanently rejected, so can never be committed to this network."
        }
        "Pending" => {
            "A payload for this transaction has been accepted into a node's mempool on the network. It's possible but not certain that it will be committed to this network."
        }
        "LikelyButNotCertainRejection" => {
            "All known payload/s for this transaction have been temporarily rejected at their last execution. It may still be possible for this transaction to be committed to this network."
        }
        _ => "No information is known about the possible outcome of this transaction.",
    }
}

/// Without the members that are null: the Gateway leaves them out.
fn given(value: Value) -> Value {
    match value {
        Value::Object(members) => members
            .into_iter()
            .filter(|(_, member)| !member.is_null())
            .collect::<Map<_, _>>()
            .into(),
        other => other,
    }
}

fn committed_item(committed: &Committed) -> Value {
    let name = committed.status();
    given(json!({
        "payload_hash": committed.payload,
        "status": name,
        "payload_status": name,
        "payload_status_description": payload_description(name),
        "error_message": committed.failure,
        "handling_status": "Concluded",
        "handling_status_reason": "The transaction is committed",
    }))
}

fn pending_item(of: &Tracked, payload: &str, expired: Option<&str>) -> Value {
    let expired = expired
        .filter(|_| of.payload_status.priority() <= PayloadStatus::PermanentlyRejected.priority());
    let (status, last) = match expired {
        Some(why) => (PayloadStatus::PermanentlyRejected, Some(why)),
        None => (of.payload_status, of.last_rejection.as_deref()),
    };
    let first = of.first_rejection.as_deref().or(expired);
    let name = payload_name(status);
    given(json!({
        "payload_hash": payload,
        "status": legacy(name),
        "payload_status": name,
        "payload_status_description": payload_description(name),
        "error_message": first,
        "latest_error_message": last.filter(|_| last != first),
        "handling_status": if of.handling { "HandlingSubmission" } else { "Concluded" },
        "handling_status_reason": of.handling_reason,
        "submission_error": of.submit_error,
    }))
}

/// The answer at `state` for an intent committed as `committed`, if it is by then, and submitted
/// here as `submitted`; `written` writes a transaction's hash.
pub(crate) fn status_answer(
    state: &LedgerState,
    committed: Option<&Committed>,
    submitted: &[Tracked],
    written: impl Fn(&Hash) -> String,
) -> Value {
    let mut payloads: Vec<Value> = committed.map(committed_item).into_iter().collect();
    let mut intent = (IntentStatus::Unknown, None);
    let mut end_epoch = None;
    for of in submitted {
        let payload = written(&of.hash);
        if committed.is_some_and(|c| c.payload == payload) {
            continue;
        }
        end_epoch = Some(of.end_epoch);
        let expired = (state.epoch >= of.end_epoch).then(|| {
            format!(
                "Transaction has expired, as its expiry epoch of {} has been reached.",
                of.end_epoch
            )
        });
        if priority(of.intent_status) >= priority(intent.0) {
            intent = (of.intent_status, of.last_rejection.clone());
        }
        if expired.is_some() && priority(IntentStatus::PermanentRejection) >= priority(intent.0) {
            intent = (IntentStatus::PermanentRejection, expired.clone());
        }
        payloads.push(pending_item(of, &payload, expired.as_deref()));
    }
    let (name, error) = match committed {
        Some(c) => (c.status(), c.failure.clone()),
        None => (intent_name(intent.0), intent.1),
    };
    let may_expire = matches!(name, "Unknown" | "LikelyButNotCertainRejection" | "Pending");
    given(json!({
        "ledger_state": state,
        "status": legacy(name),
        "intent_status": name,
        "intent_status_description": intent_description(name),
        "known_payloads": payloads,
        "committed_state_version": committed.map(|c| c.version),
        "permanently_rejects_at_epoch": end_epoch.filter(|_| may_expire),
        "error_message": error,
    }))
}

#[cfg(test)]
#[path = "tx_status_tests.rs"]
mod tests;
