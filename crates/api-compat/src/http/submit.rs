//! `/transaction/submit`: the transaction checked as the Gateway checks it, given to this
//! machine's node over its Core API, and given again while it may still be committed
//! (`SubmissionService`, `PendingTransactionResubmissionService`).

use std::sync::{Arc, Weak};
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Extension, State};
use axum::response::Response;
use radix_common::crypto::Hash;
use radix_common::network::NetworkDefinition;
use radix_common::types::Epoch;
use radix_transactions::model::{
    HasNotarizedTransactionHash as _, HasTransactionIntentHash as _, NotarizedTransactionV1,
    NotarizedTransactionV2, RawNotarizedTransaction, TransactionPayload as _,
};
use radix_transactions::validation::TransactionValidator;
use serde_json::json;
use tokio::sync::oneshot;
use tokio::time::Instant;
use tower::ServiceBuilder;
use tower::layer::util::{Identity, Stack};

use crate::cost::Work;
use crate::cost::still_paid;
use crate::faults::record_submission;
use crate::http::at_state::current_state;
use crate::http::errors::{failed, internal, invalid_transaction};
use crate::http::node::{NO_NODE, NotAsked, on_its_own_thread, refused};
use crate::http::parse::parse_body;
use crate::http::reads::{Answer, Reading, ok_page, read};
use crate::http::{ApiState, check_lag, previews};
use crate::node_said::Said;
use crate::shapes;
use crate::submissions::{FIRST_WAIT, Submissions, Submitted};
use crate::turns::Turns;

/// The Gateway's `SubmitTransactionNodeRequestTimeoutMilliseconds`.
const WITHIN: Duration = Duration::from_secs(4);

/// How many submissions the node is given at once for this API; more wait, holding no thread.
const AT_ONCE: usize = 4;
static SUBMISSIONS: Turns = Turns::new(AT_ONCE, Work::Submissions);

type Layers = ServiceBuilder<Stack<Extension<Arc<Submissions>>, Stack<DefaultBodyLimit, Identity>>>;

/// What the route needs besides the API's state: its body limit and what was submitted.
pub(super) fn layer(submissions: Arc<Submissions>) -> Layers {
    ServiceBuilder::new()
        .layer(DefaultBodyLimit::max(previews::MAX_BODY))
        .layer(Extension(submissions))
}

/// What a notarized transaction says of itself, once it is known to be well made.
#[derive(Debug)]
struct Notarized {
    hash: Hash,
    intent: Hash,
    start: Epoch,
    end: Epoch,
}

/// Reads and checks a transaction without the ledger; why not, in the Gateway's words.
fn notarized(payload: &[u8], network: &NetworkDefinition) -> Result<Notarized, String> {
    let validator = TransactionValidator::new_with_latest_config(network);
    let raw = RawNotarizedTransaction::from_slice(payload);
    let unread = |_| "Expected notarized transaction".to_owned();
    // The error's `Debug` is what the Gateway's toolkit gives as its text.
    let (hash, intent, start, end) = match payload.get(2) {
        Some(3) => {
            let transaction = NotarizedTransactionV1::from_raw(&raw).map_err(unread)?;
            let checked = transaction
                .prepare_and_validate(&validator)
                .map_err(|e| format!("Invalid transaction: {e:?}"))?;
            let header = &transaction.signed_intent.intent.header;
            (
                checked.prepared.notarized_transaction_hash(),
                checked.prepared.transaction_intent_hash(),
                header.start_epoch_inclusive,
                header.end_epoch_exclusive,
            )
        }
        Some(12) => {
            let transaction = NotarizedTransactionV2::from_raw(&raw).map_err(unread)?;
            let checked = transaction
                .prepare_and_validate(&validator)
                .map_err(|e| format!("Invalid transaction: {e:?}"))?;
            let intent = &transaction.signed_transaction_intent.transaction_intent;
            let header = &intent.root_intent_core.header;
            (
                checked.prepared.notarized_transaction_hash(),
                checked.prepared.transaction_intent_hash(),
                header.start_epoch_inclusive,
                header.end_epoch_exclusive,
            )
        }
        _ => {
            return Err(
                "Invalid transaction: Unable to decode transaction. Unexpected payload prefix."
                    .into(),
            );
        }
    };
    Ok(Notarized {
        hash: hash.0,
        intent: intent.0,
        start,
        end,
    })
}

/// `CheckPendingTransactionEpochValidity`: the node takes a transaction one epoch early.
fn in_its_epochs(transaction: &Notarized, current: u64) -> Result<(), String> {
    let (start, end) = (transaction.start.number(), transaction.end.number());
    if start > current.saturating_add(1) {
        return Err(format!(
            "Transaction start epoch {start} is not yet close enough to current epoch {current}"
        ));
    }
    if end <= current {
        return Err(format!(
            "Transaction is no longer valid from epoch {end} but it is now epoch {current}"
        ));
    }
    Ok(())
}

fn checked(api: &Reading<'_>, payload: &[u8]) -> Result<Notarized, Response> {
    check_lag(api, "Read")?;
    let current = current_state(api)?.epoch;
    let transaction = notarized(payload, api.network).map_err(invalid_transaction)?;
    in_its_epochs(&transaction, current).map_err(invalid_transaction)?;
    Ok(transaction)
}

/// Gives the transaction to the node once, at `asked`, if it still is to be; when to do it again.
fn attempt(
    api: &ApiState,
    submissions: &Submissions,
    hash: &Hash,
    asked: Instant,
) -> Option<Instant> {
    let epoch = current_state(&Reading::new(api)).ok().map(|s| s.epoch);
    let payload = submissions.attempt(hash, asked, epoch)?;
    let request = json!({
        "network": api.network.logical_name,
        "notarized_transaction_hex": hex::encode(payload),
        "force_recalculate": false,
    });
    let request = request.to_string();
    let answer = match &api.node {
        Some(node) => node.post("/core/transaction/submit", request.as_bytes(), WITHIN),
        None => Err(NO_NODE.into()),
    };
    match &answer {
        Ok((200 | 400..=499, _)) => {}
        Ok((status, body)) => record_submission(&refused(*status, body)),
        Err(why) => record_submission(why),
    }
    let timed_out = (asked.elapsed() >= WITHIN).then_some(WITHIN);
    let said = Said::of(answer.as_ref().ok(), timed_out);
    submissions.said(hash, said, asked, epoch)
}

/// Gives the transaction to the node until it is not to be given to it any more; says on
/// `first` when the first attempt ended. Between attempts it does not hold the index open: once
/// nobody serves from it, it ends.
async fn keep_submitting(
    api: Weak<ApiState>,
    submissions: Arc<Submissions>,
    hash: Hash,
    first: oneshot::Sender<()>,
) {
    let mut first = Some(first);
    loop {
        let now = Instant::now();
        let Some(api) = api.upgrade() else { return };
        let submissions = Arc::clone(&submissions);
        let attempt = on_its_own_thread((&SUBMISSIONS, Duration::ZERO), move || {
            attempt(&api, &submissions, &hash, now)
        });
        // Each attempt has its own time to wait for a turn.
        let next = still_paid(attempt).await;
        if let Some(first) = first.take() {
            // Nobody listens when the client is gone.
            let _ = first.send(());
        }
        let Some(next) = next_attempt(next, now) else {
            return;
        };
        tokio::time::sleep_until(next).await;
    }
}

/// When to go on after the attempt at `asked`. One that could not even be made is told to the
/// operator, and made after the first wait.
fn next_attempt(made: Result<Option<Instant>, NotAsked>, asked: Instant) -> Option<Instant> {
    made.unwrap_or_else(|why| {
        record_submission(match &why {
            NotAsked::Busy => "too many submissions wait for it",
            NotAsked::Failed(why) => why,
        });
        Some(asked + FIRST_WAIT)
    })
}

/// `/transaction/submit`.
pub(super) async fn submit(
    State(api): State<Arc<ApiState>>,
    Extension(submissions): Extension<Arc<Submissions>>,
    body: Bytes,
) -> Answer {
    let request = parse_body::<shapes::TransactionSubmitRequest>(&body, &api.network)?;
    let hex = request["notarized_transaction_hex"].as_str();
    let payload = hex::decode(hex.unwrap_or_default())
        .map_err(|_| internal("a transaction's hex does not read"))?;
    let (transaction, payload) = read(&api, move |index| {
        checked(index, &payload).map(|t| (t, payload))
    })
    .await?;
    let hash = transaction.hash;
    let submitted = Submitted {
        hash,
        intent: transaction.intent,
        end_epoch: transaction.end.number(),
    };
    let begin = submissions.add(submitted, &payload, Instant::now());
    if begin {
        let (first, ended) = oneshot::channel();
        // On its own, so that it goes on when the client leaves.
        let submitting =
            keep_submitting(Arc::downgrade(&api), Arc::clone(&submissions), hash, first);
        tokio::spawn(still_paid(submitting));
        ended
            .await
            .map_err(|e| failed("the submission stopped", e))?;
    }
    match submissions.never(&hash) {
        Some(why) => Err(invalid_transaction(why)),
        None => ok_page(json!({"duplicate": !begin})),
    }
}

/// The system had no thread for it: the transaction is still to be given to the node.
#[cfg(test)]
#[test]
fn an_attempt_that_could_not_be_made_is_made_later() {
    let (asked, wait) = (Instant::now(), Duration::from_secs(10));
    for why in [NotAsked::Busy, NotAsked::Failed("no thread".into())] {
        assert_eq!(next_attempt(Err(why), asked), Some(asked + wait));
    }
    assert_eq!(next_attempt(Ok(None), asked), None);
    assert_eq!(next_attempt(Ok(Some(asked)), asked), Some(asked));
}
