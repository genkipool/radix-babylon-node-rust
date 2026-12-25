//! What the node says of a transaction given to it, and what that tells of the transaction's
//! fate and of its intent's (`TransactionSubmitter` and the ledger statuses of the Gateway).

use std::time::Duration;

use serde_json::Value;

/// What is known of a transaction's own fate (`PendingTransactionPayloadLedgerStatus`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PayloadStatus {
    Unknown,
    TransientlyAccepted,
    TransientlyRejected,
    PermanentlyRejected,
    /// Its intent is committed in another transaction.
    ClashingCommit,
    /// The node has it committed.
    CommitPending,
}

impl PayloadStatus {
    /// `ReplacementPriority`: a status gives way to one of the same priority or higher.
    pub(crate) const fn priority(self) -> u8 {
        match self {
            Self::Unknown => 0,
            Self::TransientlyAccepted | Self::TransientlyRejected => 1,
            Self::PermanentlyRejected => 2,
            Self::ClashingCommit | Self::CommitPending => 3,
        }
    }

    /// Why the transaction is not given to the node any more, when this status ends it.
    pub(crate) const fn ends(self) -> Option<&'static str> {
        match self {
            Self::Unknown | Self::TransientlyAccepted | Self::TransientlyRejected => None,
            Self::PermanentlyRejected => {
                Some("Concluded due to PayloadLedgerStatus of PermanentlyRejected")
            }
            Self::ClashingCommit => Some("Concluded due to PayloadLedgerStatus of ClashingCommit"),
            Self::CommitPending => Some("Concluded due to PayloadLedgerStatus of CommitPending"),
        }
    }
}

/// What a transaction says of its intent's fate (`PendingTransactionIntentLedgerStatus`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum IntentStatus {
    Unknown,
    LikelyButNotCertainRejection,
    PossibleToCommit,
    PermanentRejection,
    CommitPending,
}

impl IntentStatus {
    /// `ReplacementPriorityForSinglePayload`.
    pub(crate) const fn priority(self) -> u8 {
        match self {
            Self::Unknown => 0,
            Self::LikelyButNotCertainRejection | Self::PossibleToCommit => 1,
            Self::PermanentRejection => 3,
            Self::CommitPending => 4,
        }
    }
}

/// What the node said of a transaction (`NodeSubmissionResult`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Said {
    /// Its mempool has it.
    Accepted,
    /// Its intent is committed, in this transaction (`same`) or another.
    Committed { same: bool },
    /// Refused, and whether for good: the transaction, and any other of its intent.
    Rejected {
        why: String,
        payload_forever: bool,
        intent_forever: bool,
    },
    /// Nothing about its fate; what went wrong.
    NotTaken(String),
}

impl Said {
    /// The answer of the Core API's `/core/transaction/submit`, `None` when there was none.
    pub(crate) fn of(answer: Option<&(u16, Vec<u8>)>, timed_out: Option<Duration>) -> Self {
        let unknown = || Self::NotTaken("Unknown error".into());
        let body = match (answer, timed_out) {
            (Some((200, _)), _) => return Self::Accepted,
            (Some((400..=499, body)), _) => body,
            (None, Some(after)) => {
                let seconds = after.as_secs();
                return Self::NotTaken(format!(
                    "Submission to node timed-out after {seconds} seconds"
                ));
            }
            _ => return unknown(),
        };
        let body: Value = serde_json::from_slice(body).unwrap_or_default();
        let details = &body["details"];
        match details["type"].as_str() {
            Some("IntentAlreadyCommitted") => Self::Committed {
                same: details["committed_as"]["is_same_transaction"] == true,
            },
            Some("Rejected") => Self::Rejected {
                why: details["error_message"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
                payload_forever: details["is_payload_rejection_permanent"] == true,
                intent_forever: details["is_intent_rejection_permanent"] == true,
            },
            Some("PriorityThresholdNotMet") => Self::NotTaken(format!(
                "Insufficient tip percentage of {}; min tip percentage {}",
                details["tip_percentage"],
                // Absent when no tip would do; the Gateway writes nothing for it either.
                details
                    .get("min_tip_percentage_required")
                    .filter(|min| !min.is_null())
                    .map(Value::to_string)
                    .unwrap_or_default(),
            )),
            _ => unknown(),
        }
    }

    pub(crate) const fn statuses(&self) -> (PayloadStatus, IntentStatus) {
        match self {
            Self::Accepted => (
                PayloadStatus::TransientlyAccepted,
                IntentStatus::PossibleToCommit,
            ),
            Self::Committed { same: true } => {
                (PayloadStatus::CommitPending, IntentStatus::CommitPending)
            }
            Self::Committed { same: false } => {
                (PayloadStatus::ClashingCommit, IntentStatus::CommitPending)
            }
            Self::Rejected {
                payload_forever,
                intent_forever,
                ..
            } => (
                if *payload_forever {
                    PayloadStatus::PermanentlyRejected
                } else {
                    PayloadStatus::TransientlyRejected
                },
                if *intent_forever {
                    IntentStatus::PermanentRejection
                } else {
                    IntentStatus::LikelyButNotCertainRejection
                },
            ),
            Self::NotTaken(_) => (PayloadStatus::Unknown, IntentStatus::Unknown),
        }
    }
}

#[cfg(test)]
#[path = "node_said_tests.rs"]
mod tests;
