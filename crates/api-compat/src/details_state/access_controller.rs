//! An access controller's `state`: radix-engine's `AccessControllerV2Substate`, mirrored, and
//! its Core API JSON as the Gateway keeps it.

use radix_common::address::AddressBech32Encoder;
use radix_common::data::scrypto::ScryptoValue;
use radix_common::data::scrypto::model::Own;
use radix_common::prelude::{ResourceAddress, ScryptoSbor};
use radix_common::time::Instant;
use radix_engine_interface::blueprints::access_controller::RecoveryProposal;
use radix_engine_interface::blueprints::resource::AccessRule;
use serde_json::{Value, json};

use super::vaults::vault_reference;
use crate::address::encode;
use crate::details::access_rule_json;
use crate::ledger::iso_millis;
use crate::metadata_value::{INSTANT_MAX, INSTANT_MIN};
use crate::nf_data::DataError;
use crate::substates::decode_value;
use radixd_ingest::field_payload;

/// radix-engine's `AccessControllerV2Substate`, mirrored so it decodes the same.
#[derive(Debug, Clone, PartialEq, Eq, ScryptoSbor)]
pub(super) struct AccessControllerState {
    controlled_asset: Own,
    xrd_fee_vault: Option<Own>,
    timed_recovery_delay_in_minutes: Option<u32>,
    pub(super) recovery_badge: ResourceAddress,
    state: (Locking, PrimaryRecovery, Withdraw, RoleRecovery, Withdraw),
}

#[derive(Debug, Clone, PartialEq, Eq, ScryptoSbor)]
enum Locking {
    Unlocked,
    Locked,
}

#[derive(Debug, Clone, PartialEq, Eq, ScryptoSbor)]
enum Withdraw {
    NoAttempt,
    Attempt,
}

#[derive(Debug, Clone, PartialEq, Eq, ScryptoSbor)]
enum PrimaryRecovery {
    NoAttempt,
    Attempt(Box<RecoveryProposal>),
}

#[derive(Debug, Clone, PartialEq, Eq, ScryptoSbor)]
enum RoleRecovery {
    NoAttempt,
    Attempt(Box<RecoveryKind>),
}

#[derive(Debug, Clone, PartialEq, Eq, ScryptoSbor)]
enum RecoveryKind {
    Untimed(RecoveryProposal),
    Timed {
        proposal: RecoveryProposal,
        allowed_after: Instant,
    },
}

/// An access controller's state from its substate, of either version: the second added
/// `xrd_fee_vault` to the first.
pub(super) fn access_controller_state(row: &[u8]) -> Option<AccessControllerState> {
    let ScryptoValue::Enum {
        discriminator,
        fields,
    } = field_payload(row).ok()?
    else {
        return None;
    };
    let [ScryptoValue::Tuple { mut fields }] = <[ScryptoValue; 1]>::try_from(fields).ok()? else {
        return None;
    };
    match discriminator {
        0 if !fields.is_empty() => fields.insert(
            1,
            ScryptoValue::Enum {
                discriminator: 0,
                fields: vec![],
            },
        ),
        1 => {}
        _ => return None,
    }
    decode_value(&ScryptoValue::Tuple { fields })
}

/// Adds the delay of timed recoveries, when there is one. The Gateway's SDK leaves out a zero,
/// so a delay of no minutes reads as none.
fn put_delay(json: &mut Value, minutes: Option<u32>) {
    if let Some(minutes) = minutes.filter(|m| *m != 0) {
        json["timed_recovery_delay_minutes"] = json!(minutes);
    }
}

fn proposal_json(
    enc: &AddressBech32Encoder,
    proposal: &RecoveryProposal,
) -> Result<Value, DataError> {
    let rule = |rule: &AccessRule| access_rule_json(enc, rule).ok_or(DataError::Malformed);
    let rules = &proposal.rule_set;
    let mut json = json!({
        "primary_role": rule(&rules.primary_role)?,
        "recovery_role": rule(&rules.recovery_role)?,
        "confirmation_role": rule(&rules.confirmation_role)?,
    });
    put_delay(&mut json, proposal.timed_recovery_delay_in_minutes);
    Ok(json)
}

/// A `ScryptoInstant`; `date_time` is null outside the years 1583 to
/// 9999, which the Core API does not write (it does not clamp them, as metadata's are).
fn instant_json(instant: Instant) -> Value {
    let seconds = instant.seconds_since_unix_epoch;
    json!({
        "unix_timestamp_seconds": seconds.to_string(),
        "date_time": (INSTANT_MIN..=INSTANT_MAX).contains(&seconds).then(|| iso_millis(seconds * 1000)),
    })
}

pub(super) fn access_controller_json(
    enc: &AddressBech32Encoder,
    controller: &AccessControllerState,
) -> Result<Value, DataError> {
    let vault = |vault: &Own| vault_reference(enc, vault.as_node_id());
    let (locking, primary, primary_withdraw, recovery, recovery_withdraw) = &controller.state;
    let primary = match primary {
        PrimaryRecovery::NoAttempt => None,
        PrimaryRecovery::Attempt(proposal) => {
            Some(json!({"recovery_proposal": proposal_json(enc, proposal)?}))
        }
    };
    let recovery = match recovery {
        RoleRecovery::NoAttempt => None,
        RoleRecovery::Attempt(kind) => {
            let (proposal, after) = match kind.as_ref() {
                RecoveryKind::Untimed(proposal) => (proposal, None),
                RecoveryKind::Timed {
                    proposal,
                    allowed_after,
                } => (proposal, Some(instant_json(*allowed_after))),
            };
            Some(json!({
                "recovery_proposal": proposal_json(enc, proposal)?,
                "allow_timed_recovery_after": after,
            }))
        }
    };
    let mut json = json!({
        "controlled_vault": vault(&controller.controlled_asset)?,
        "xrd_fee_vault": controller.xrd_fee_vault.as_ref().map(vault).transpose()?,
        "recovery_badge_resource_address": encode(enc, controller.recovery_badge.as_node_id())?,
        "is_primary_role_locked": *locking == Locking::Locked,
        "primary_role_recovery_attempt": primary,
        "has_primary_role_badge_withdraw_attempt": *primary_withdraw == Withdraw::Attempt,
        "recovery_role_recovery_attempt": recovery,
        "has_recovery_role_badge_withdraw_attempt": *recovery_withdraw == Withdraw::Attempt,
    });
    put_delay(&mut json, controller.timed_recovery_delay_in_minutes);
    Ok(json)
}

#[cfg(test)]
#[path = "access_controller_tests.rs"]
pub(super) mod tests;
