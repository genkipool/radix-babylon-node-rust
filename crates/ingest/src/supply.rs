//! Resource supply: what the Gateway's `ResourceSupplyProcessor` reads from a transaction.
//!
//! A resource manager emits, from its main module, `MintFungibleResourceEvent` and
//! `BurnFungibleResourceEvent` (an `amount`) when fungible, `MintNonFungibleResourceEvent` and
//! `BurnNonFungibleResourceEvent` (a set of `ids`) when non-fungible (radix-engine
//! `blueprints/resource/events/resource_manager.rs`). The Gateway adds each event's amount, a
//! non-fungible event counting its ids as that many whole tokens, to the resource's totals:
//! minted, burned and supply (minted less burned).
//!
//! Amounts are kept in attos (10^-18) as `U256`: an event's amount is at most `2^191 - 1`
//! attos and a ledger never holds `2^64` events, so a resource's running total always fits.

use radix_common::math::{I192, U256};
use radix_common::prelude::*;
use radix_engine_interface::api::ModuleId;
use radix_engine_interface::types::Emitter;
use radixd_ledger_types::{ApplicationEvent, LedgerTransactionReceipt};

const MINT_FUNGIBLE: &str = "MintFungibleResourceEvent";
const BURN_FUNGIBLE: &str = "BurnFungibleResourceEvent";
const MINT_NON_FUNGIBLE: &str = "MintNonFungibleResourceEvent";
const BURN_NON_FUNGIBLE: &str = "BurnNonFungibleResourceEvent";

/// Attos in one whole token: a non-fungible id counts as one.
pub const ATTOS_PER_TOKEN: U256 = U256::from_digits([1_000_000_000_000_000_000, 0, 0, 0]);

#[derive(Debug, Clone, PartialEq, Eq, ScryptoSbor)]
struct AmountEvent {
    amount: Decimal,
}

#[derive(Debug, Clone, PartialEq, Eq, ScryptoSbor)]
struct IdsEvent {
    ids: IndexSet<NonFungibleLocalId>,
}

/// Why a transaction's supply changes cannot be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SupplyError {
    /// A resource manager's mint or burn event whose data does not decode.
    Undecodable(NodeId),
    /// A fungible mint or burn of less than zero: never what the engine emits.
    Negative(NodeId),
    /// A total that does not fit 256 bits: never on a real ledger.
    Overflow,
    /// A resource with more burned than minted: never on a ledger read from genesis.
    BurnedMoreThanMinted(NodeId),
}

/// A resource's mints and burns: in one transaction, or running totals.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Supply {
    /// Attos minted.
    pub minted: U256,
    /// Attos burned.
    pub burned: U256,
}

impl Supply {
    /// Both totals after adding `other`'s.
    ///
    /// # Errors
    /// [`SupplyError::Overflow`] when a total does not fit 256 bits.
    pub fn checked_add(self, other: Self) -> Result<Self, SupplyError> {
        Ok(Supply {
            minted: self
                .minted
                .checked_add(other.minted)
                .ok_or(SupplyError::Overflow)?,
            burned: self
                .burned
                .checked_add(other.burned)
                .ok_or(SupplyError::Overflow)?,
        })
    }

    /// Minted less burned, `None` when more was burned than minted (never on a ledger read
    /// from genesis).
    #[must_use]
    pub fn total(self) -> Option<U256> {
        self.minted.checked_sub(self.burned)
    }

    /// The row value: minted ‖ burned, each 32 bytes little-endian.
    #[must_use]
    pub fn to_bytes(self) -> [u8; 64] {
        let mut out = [0u8; 64];
        out[..32].copy_from_slice(&self.minted.to_le_bytes());
        out[32..].copy_from_slice(&self.burned.to_le_bytes());
        out
    }

    /// A row value back, `None` when it is not 64 bytes.
    #[must_use]
    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        if bytes.len() != 64 {
            return None;
        }
        let (minted, burned) = bytes.split_at(32);
        Some(Supply {
            minted: U256::from_le_bytes(minted),
            burned: U256::from_le_bytes(burned),
        })
    }
}

/// Attos as a decimal number of tokens the way the Gateway prints them (its `TokenAmount`):
/// the integer part, then a point and the fraction without trailing zeros when there is one.
#[must_use]
#[expect(
    clippy::arithmetic_side_effects,
    reason = "divided by a constant that is not zero"
)]
pub fn token_string(attos: U256) -> String {
    let per = ATTOS_PER_TOKEN;
    let whole = attos / per;
    let fraction = attos % per;
    if fraction == U256::ZERO {
        return whole.to_string();
    }
    let digits = format!("{fraction:0>18}");
    format!("{whole}.{}", digits.trim_end_matches('0'))
}

/// What one event adds to its resource, `None` when it is not a resource manager's mint or
/// burn.
fn event_supply(event: &ApplicationEvent) -> Option<Result<(NodeId, Supply), SupplyError>> {
    let Emitter::Method(resource, ModuleId::Main) = &event.type_id.0 else {
        return None;
    };
    let resource = *resource;
    let name = event.type_id.1.as_str();
    let (fungible, mint) = match name {
        MINT_FUNGIBLE => (true, true),
        BURN_FUNGIBLE => (true, false),
        MINT_NON_FUNGIBLE => (false, true),
        BURN_NON_FUNGIBLE => (false, false),
        _ => return None,
    };
    let kind = if fungible {
        EntityType::GlobalFungibleResourceManager
    } else {
        EntityType::GlobalNonFungibleResourceManager
    };
    if resource.entity_type() != Some(kind) {
        return None;
    }
    Some(amount(event, resource, fungible).map(|attos| {
        let supply = if mint {
            Supply {
                minted: attos,
                burned: U256::ZERO,
            }
        } else {
            Supply {
                minted: U256::ZERO,
                burned: attos,
            }
        };
        (resource, supply)
    }))
}

/// A mint or burn event's amount in attos.
fn amount(event: &ApplicationEvent, resource: NodeId, fungible: bool) -> Result<U256, SupplyError> {
    if fungible {
        let amount = scrypto_decode::<AmountEvent>(&event.data)
            .map_err(|_| SupplyError::Undecodable(resource))?
            .amount;
        let attos: I192 = amount.attos();
        return U256::try_from(attos).map_err(|_| SupplyError::Negative(resource));
    }
    let ids = scrypto_decode::<IdsEvent>(&event.data)
        .map_err(|_| SupplyError::Undecodable(resource))?
        .ids;
    U256::from(ids.len() as u64)
        .checked_mul(ATTOS_PER_TOKEN)
        .ok_or(SupplyError::Overflow)
}

/// Each resource's mints and burns in one transaction, in the order of its first event.
///
/// # Errors
/// Any of [`SupplyError`].
pub fn supply_changes(
    receipt: &LedgerTransactionReceipt,
) -> Result<IndexMap<NodeId, Supply>, SupplyError> {
    let mut out: IndexMap<NodeId, Supply> = IndexMap::new();
    for event in &receipt.application_events {
        let Some(change) = event_supply(event) else {
            continue;
        };
        let (resource, supply) = change?;
        let entry = out.entry(resource).or_default();
        *entry = entry.checked_add(supply)?;
    }
    Ok(out)
}

#[cfg(test)]
#[path = "supply_tests.rs"]
mod tests;
