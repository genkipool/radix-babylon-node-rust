//! A committed transaction as the Gateway shows it (`TransactionQuerier.MapTransactions`),
//! made from what the node says of it (`/core/stream/transactions`): the receipt is the node's,
//! with its events read by their schemas, and the index tells the round, which global entities
//! the changed substates are of and what the events' emitters are. The Gateway writes the
//! receipt's absent members as null; here they are left out.

use std::collections::HashSet;

use radix_common::address::{AddressBech32Decoder, AddressBech32Encoder};
use radix_common::prelude::*;
use radixd_index_store::View;
use radixd_ledger_types::RoundInfo;
use serde_json::{Map, Value, json};

use crate::details::ancestors;
use crate::ledger::iso_millis;
use crate::nf_data::DataError;

mod events;
mod user_parts;

use user_parts::put_user_parts;

/// `TransactionDetailsOptIns`: what the answer has besides what it always has.
#[derive(Debug, Clone, Copy)]
#[allow(clippy::struct_excessive_bools, reason = "the request's own flags")]
pub(crate) struct OptIns {
    raw_hex: bool,
    state_changes: bool,
    fee_summary: bool,
    fee_source: bool,
    fee_destination: bool,
    costing_parameters: bool,
    events: bool,
    detailed_events: bool,
    output: bool,
    affected_global_entities: bool,
    manifest_instructions: bool,
    balance_changes: bool,
}

impl OptIns {
    /// The request's `opt_ins`: every one is off unless asked for, but the receipt's output.
    pub(crate) fn of(request: &Value) -> Self {
        let given = |name: &str| request["opt_ins"].get(name).and_then(Value::as_bool);
        let on = |name: &str| given(name) == Some(true);
        Self {
            raw_hex: on("raw_hex"),
            state_changes: on("receipt_state_changes"),
            fee_summary: on("receipt_fee_summary"),
            fee_source: on("receipt_fee_source"),
            fee_destination: on("receipt_fee_destination"),
            costing_parameters: on("receipt_costing_parameters"),
            events: on("receipt_events"),
            detailed_events: on("detailed_events"),
            output: given("receipt_output") != Some(false),
            affected_global_entities: on("affected_global_entities"),
            manifest_instructions: on("manifest_instructions"),
            balance_changes: on("balance_changes"),
        }
    }

    /// What the node is asked for the `count` transactions from `version` on: no more than is
    /// shown.
    pub(crate) fn node_request(self, network: &str, version: u64, count: usize) -> Value {
        json!({
            "network": network,
            "from_state_version": version,
            "limit": count,
            "sbor_format_options": {"raw": true, "programmatic_json": false},
            "transaction_format_options": {
                "manifest": self.manifest_instructions,
                "blobs": false,
                "message": true,
                "balance_changes": self.balance_changes,
                "raw_system_transaction": false,
                "raw_notarized_transaction": true,
                "raw_ledger_transaction": false,
            },
            "substate_format_options": {
                "raw": false,
                "hash": false,
                "typed": self.state_changes,
                "previous": self.state_changes,
            },
        })
    }
}

/// Puts `value` under `name` when there is one that is not null.
fn put(into: &mut Map<String, Value>, name: &str, value: impl Into<Option<Value>>) {
    if let Some(value) = value.into().filter(|v| !v.is_null()) {
        into.insert(name.to_owned(), value);
    }
}

fn str_of<'v>(of: &'v Value, name: &str) -> Result<&'v str, DataError> {
    of[name].as_str().ok_or(DataError::Malformed)
}

fn items(of: &Value) -> impl Iterator<Item = &Value> {
    of.as_array().into_iter().flatten()
}

/// The value at `pointer`, taken out; null when there is none (or `of` has no members).
pub(crate) fn take(of: &mut Value, pointer: &str) -> Value {
    of.pointer_mut(pointer).map_or(Value::Null, Value::take)
}

/// What the index knows that the node does not say.
pub(crate) struct Context<'a> {
    store: &'a View<'a>,
    enc: AddressBech32Encoder,
    dec: AddressBech32Decoder,
    /// The index's top: what is read here never changes once written.
    top: u64,
}

impl<'a> Context<'a> {
    pub(crate) fn new(store: &'a View<'a>, network: &NetworkDefinition, top: u64) -> Self {
        Self {
            store,
            enc: AddressBech32Encoder::new(network),
            dec: AddressBech32Decoder::new(network),
            top,
        }
    }

    fn node(&self, address: &str) -> Result<NodeId, DataError> {
        let (_, bytes) = self
            .dec
            .validate_and_decode(address)
            .map_err(|_| DataError::Malformed)?;
        bytes
            .try_into()
            .map(NodeId)
            .map_err(|_| DataError::Malformed)
    }

    fn address(&self, node: &NodeId) -> Result<String, DataError> {
        self.enc
            .encode(node.as_bytes())
            .map_err(|_| DataError::Malformed)
    }

    /// The address of the global entity `address` is of: itself, or the one that holds it.
    fn global(&self, address: &str) -> Result<String, DataError> {
        let node = self.node(address)?;
        if node.is_global() {
            return Ok(address.to_owned());
        }
        let (_, _, root) = ancestors(self.store, &node)?.ok_or(DataError::Malformed)?;
        self.address(&root)
    }

    /// `affected_global_entities`: whose substates changed, in the order the node lists them.
    fn affected_global_entities(&self, updates: &Value) -> Result<Value, DataError> {
        let mut entities = HashSet::new();
        let mut globals = Vec::<String>::new();
        let mut listed = HashSet::new();
        for list in [
            "created_substates",
            "updated_substates",
            "deleted_substates",
        ] {
            for substate in items(&updates[list]) {
                let address = str_of(&substate["substate_id"], "entity_address")?;
                if !entities.insert(address) {
                    continue;
                }
                let global = self.global(address)?;
                if listed.insert(global.clone()) {
                    globals.push(global);
                }
            }
        }
        Ok(json!(globals))
    }

    /// `CommittedTransactionInfo` of `transaction`, an item of the node's stream, committed in
    /// `round`.
    ///
    /// # Errors
    /// [`DataError`]: the store's, or a transaction that does not read.
    pub(crate) fn committed_info(
        &self,
        mut transaction: Value,
        round: RoundInfo,
        opt_ins: OptIns,
    ) -> Result<Value, DataError> {
        let mut from = take(&mut transaction, "/receipt");
        let status = match from["status"].as_str() {
            Some("Succeeded") => "CommittedSuccess",
            Some("Failed") => "CommittedFailure",
            _ => return Err(DataError::Malformed),
        };
        let mut info = Map::new();
        let version = take(
            &mut transaction,
            "/resultant_state_identifiers/state_version",
        );
        put(&mut info, "transaction_status", json!(status));
        put(&mut info, "state_version", version);
        put(&mut info, "epoch", json!(round.epoch));
        put(&mut info, "round", json!(round.round));
        let timestamp = iso_millis(round.proposer_timestamp_ms);
        put(&mut info, "round_timestamp", json!(timestamp));
        put(&mut info, "confirmed_at", json!(timestamp));
        put(&mut info, "fee_paid", json!(paid(&from["fee_summary"])?));
        put(&mut info, "error_message", from["error_message"].clone());
        if opt_ins.affected_global_entities {
            let affected = self.affected_global_entities(&from["state_updates"])?;
            put(&mut info, "affected_global_entities", affected);
        }

        let mut receipt = Map::new();
        put(&mut receipt, "status", json!(status));
        for (name, asked) in [
            ("error_message", true),
            ("next_epoch", true),
            ("output", opt_ins.output),
            ("fee_summary", opt_ins.fee_summary),
            ("fee_source", opt_ins.fee_source),
            ("fee_destination", opt_ins.fee_destination),
            ("costing_parameters", opt_ins.costing_parameters),
            ("state_updates", opt_ins.state_changes),
        ] {
            if asked {
                put(&mut receipt, name, take(&mut from, &format!("/{name}")));
            }
        }
        self.put_events(&mut receipt, &from["events"], opt_ins)?;
        put(&mut info, "receipt", Value::from(receipt));
        if opt_ins.balance_changes && transaction["balance_changes"].is_object() {
            let changes = balance_changes(take(&mut transaction, "/balance_changes"));
            put(&mut info, "balance_changes", changes);
        }
        put_user_parts(
            &mut info,
            take(&mut transaction, "/ledger_transaction"),
            opt_ins,
        )?;
        Ok(info.into())
    }
}

/// What the transaction paid, as the Gateway adds it: without the tip, which only `fee_summary`
/// tells.
fn paid(summary: &Value) -> Result<String, DataError> {
    let mut total = Decimal::ZERO;
    for part in [
        "xrd_total_execution_cost",
        "xrd_total_finalization_cost",
        "xrd_total_royalty_cost",
        "xrd_total_storage_cost",
    ] {
        total = str_of(summary, part)?
            .parse::<Decimal>()
            .ok()
            .and_then(|part| total.checked_add(part))
            .ok_or(DataError::Malformed)?;
    }
    Ok(total.to_string())
}

/// `TransactionBalanceChanges`: the node's changes by entity, each naming its entity.
fn balance_changes(mut from: Value) -> Value {
    let (mut fees, mut others) = (Vec::new(), Vec::new());
    if let Value::Array(entities) = take(&mut from, "/fungible_entity_balance_changes") {
        for mut entity in entities {
            let address = take(&mut entity, "/entity_address");
            for (list, into) in [
                ("/fee_balance_changes", &mut fees),
                ("/non_fee_balance_changes", &mut others),
            ] {
                if let Value::Array(changes) = take(&mut entity, list) {
                    into.extend(changes.into_iter().map(|mut change| {
                        if let Value::Object(change) = &mut change {
                            change.insert("entity_address".to_owned(), address.clone());
                        }
                        change
                    }));
                }
            }
        }
    }
    json!({
        "fungible_fee_balance_changes": fees,
        "fungible_balance_changes": others,
        "non_fungible_balance_changes": take(&mut from, "/non_fungible_entity_balance_changes"),
    })
}

/// The last round that some of the node's transactions, one after another, start.
pub(crate) fn last_round_in(transactions: &[Value]) -> Option<RoundInfo> {
    transactions.iter().rev().find_map(|transaction| {
        let update = &transaction["ledger_transaction"]["round_update_transaction"];
        Some(RoundInfo {
            epoch: update["epoch"].as_u64()?,
            round: update["round_in_epoch"].as_u64()?,
            proposer_timestamp_ms: update["proposer_timestamp"]["unix_timestamp_ms"].as_i64()?,
        })
    })
}

/// Whether one of the node's transactions is of the genesis, which is in no round.
pub(crate) fn is_genesis(transaction: &Value) -> bool {
    transaction["ledger_transaction"]["type"] == "Genesis"
}

/// Where the genesis leaves the ledger, from the substates its first transactions create.
pub(crate) fn genesis_round_in(transactions: &[Value]) -> Option<RoundInfo> {
    let created = |of: &str| {
        transactions.iter().find_map(|transaction| {
            let created = &transaction["receipt"]["state_updates"]["created_substates"];
            let mut created = created.as_array()?.iter();
            let one = created.find(|one| one["substate_id"]["substate_type"] == of)?;
            Some(&one["value"]["substate_data"]["value"])
        })
    };
    let state = created("ConsensusManagerFieldState")?;
    let time = created("ConsensusManagerFieldCurrentTime")?;
    Some(RoundInfo {
        epoch: state["epoch"].as_u64()?,
        round: state["round"].as_u64()?,
        proposer_timestamp_ms: time["proposer_timestamp"]["unix_timestamp_ms"].as_i64()?,
    })
}

#[cfg(test)]
#[path = "tx_details_tests.rs"]
mod tests;
