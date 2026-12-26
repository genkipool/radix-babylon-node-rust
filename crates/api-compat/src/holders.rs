//! `/extensions/resource-holders/page` from the index, as the Gateway's `ResourceHoldersQuerier`
//! answers it: who holds a resource, the largest amount first. It tells no ledger state and takes
//! none: the answer is always the index's top.
//!
//! Known difference: equal amounts go by the age of the holder's global entity and then by
//! address, where the Gateway goes by its own row number. A cursor's `id` is that age, and its `h`
//! the holder itself; the Gateway's cursor, without `h`, starts at the first holder of its amount,
//! so the page may tell again some of those it had told.

use radix_common::address::AddressBech32Decoder;
use radix_common::math::{Decimal, I192};
use radix_common::network::NetworkDefinition;
use radix_common::prelude::{AddressBech32Encoder, NodeId};
use radixd_index_store::{
    Rows, Table, View, decode_holder_order_key, decode_u64_value, holder_order_key,
};
use serde::Serialize;
use serde_json::{Value, json};

use crate::newtonsoft::{Class, Ty};
use crate::nf_data::DataError;
use crate::paging::{cursor_text, read_cursor};
use crate::shapes::field;

/// `ResourceHoldersCollectionItem`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Holder {
    #[serde(flatten)]
    held: Held,
    holder_address: String,
    last_updated_at_state_version: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type")]
enum Held {
    #[serde(rename = "FungibleResource")]
    Fungible { amount: String },
    #[serde(rename = "NonFungibleResource")]
    NonFungible { non_fungible_ids_count: u64 },
}

/// `ResourceHoldersResponse`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct HoldersPage {
    pub total_count: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
    pub items: Vec<Holder>,
}

/// Where a page starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Start {
    /// At the largest amount.
    Top,
    /// At the first with this amount or less (in attos).
    Amount([u8; 24]),
    /// At this holder's place: its amount, its age and itself.
    Holder([u8; 24], u64, NodeId),
    /// Past them all: nobody holds 0 or less.
    End,
}

const CURSOR: Class = Class {
    name: "ResourceHoldersCursor",
    creator: true,
    fields: &[
        field("id", Ty::Int64),
        field("b", Ty::Str),
        // Ours: the Gateway leaves out what it does not know.
        field("h", Ty::Str),
    ],
};

/// Where a cursor starts its page: at the top for no cursor and for one that does not read (see
/// [`read_cursor`]). `None` when its amount is no number, where the Gateway fails (see
/// docs/OFFICIAL-ISSUES.md).
pub(crate) fn read_start(cursor: Option<&str>, network: &NetworkDefinition) -> Option<Start> {
    let Some(read) = read_cursor(cursor, &CURSOR) else {
        return Some(Start::Top);
    };
    let Some(amount) = read.get("b").and_then(Value::as_str) else {
        return Some(Start::Top);
    };
    let start = read_amount(amount)?;
    let holder = || {
        let address = read.get("h")?.as_str()?;
        let decoder = AddressBech32Decoder::new(network);
        let (_, node) = decoder.validate_and_decode(address).ok()?;
        let age = u64::try_from(read.get("id")?.as_i64()?).ok()?;
        Some((age, NodeId(node.try_into().ok()?)))
    };
    Some(match (start, holder()) {
        (Start::Amount(attos), Some((age, node))) => Start::Holder(attos, age, node),
        (start, _) => start,
    })
}

/// An amount in attos as Postgres reads a `numeric`: decimals, an exponent and spaces around are
/// fine, and `NaN` is above every number. Amounts are whole, so a fraction is dropped.
fn read_amount(text: &str) -> Option<Start> {
    let text = text.trim_matches(|c: char| c.is_ascii_whitespace() || c == '\x0b');
    if text.eq_ignore_ascii_case("nan") {
        return Some(Start::Top);
    }
    let (negative, number) = match text.strip_prefix('-') {
        Some(number) => (true, number),
        None => (false, text.strip_prefix('+').unwrap_or(text)),
    };
    let (number, exponent) = match number.split_once(['e', 'E']) {
        Some((number, exponent)) => (number, exponent.parse::<i32>().ok()?),
        None => (number, 0),
    };
    let (whole, fraction) = number.split_once('.').unwrap_or((number, ""));
    let digits = [whole, fraction].concat();
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let significant = digits.trim_start_matches('0');
    if negative || significant.is_empty() {
        return Some(Start::End);
    }
    // How many of its digits are before the point, the exponent applied.
    let zeros = i64::try_from(digits.len() - significant.len()).ok()?;
    let before = i64::try_from(whole.len()).ok()? - zeros + i64::from(exponent);
    let Some(before) = usize::try_from(before).ok().filter(|n| *n > 0) else {
        return Some(Start::End);
    };
    // 2^191, past every amount, has 58 digits.
    if before > 58 {
        return Some(Start::Top);
    }
    let kept: String = significant
        .chars()
        .chain(std::iter::repeat('0'))
        .take(before)
        .collect();
    let attos = kept.parse::<I192>();
    Some(attos.map_or(Start::Top, |attos| Start::Amount(attos.to_le_bytes())))
}

/// At most `limit` of the holders of `resource`, from `start`.
///
/// # Errors
/// The store's, or a malformed row.
pub(crate) fn holders_page(
    store: &View<'_>,
    enc: &AddressBech32Encoder,
    resource: &NodeId,
    (start, limit): (&Start, usize),
) -> Result<HoldersPage, DataError> {
    let prefix = resource.as_bytes();
    let count = store.lookup(Table::HolderOrder, prefix)?;
    let total_count = count.map_or(Some(0), |count| decode_u64_value(&count));
    let mut page = HoldersPage {
        total_count: total_count.ok_or(DataError::Malformed)?,
        next_cursor: None,
        items: Vec::new(),
    };
    let from = match start {
        Start::End => return Ok(page),
        // Past the count's row; an amount's first byte is never 0 here.
        Start::Top => [prefix, &[0]].concat(),
        Start::Amount(attos) => holder_order_key(prefix, *attos, 0, &[]),
        Start::Holder(attos, age, holder) => {
            holder_order_key(prefix, *attos, *age, holder.as_bytes())
        }
    };
    for (row, updated) in store.rows_from(Table::HolderOrder, &from, limit.saturating_add(1))? {
        if !row.starts_with(prefix) {
            break;
        }
        let (_, attos, age, holder) = decode_holder_order_key(&row).ok_or(DataError::Malformed)?;
        let holder_address = enc.encode(&holder).map_err(|_| DataError::Malformed)?;
        let attos = I192::from_le_bytes(&attos);
        if page.items.len() == limit {
            let next = json!({"id": age, "b": attos.to_string(), "h": holder_address});
            page.next_cursor = Some(cursor_text(next.to_string().as_bytes()));
            break;
        }
        page.items.push(Holder {
            held: held(resource, Decimal::from_attos(attos))?,
            holder_address,
            last_updated_at_state_version: decode_u64_value(&updated)
                .ok_or(DataError::Malformed)?,
        });
    }
    Ok(page)
}

/// An amount as the resource's kind tells it: a fungible one's, or how many ids.
fn held(resource: &NodeId, amount: Decimal) -> Result<Held, DataError> {
    let amount = amount.to_string();
    if resource.is_global_fungible_resource_manager() {
        return Ok(Held::Fungible { amount });
    }
    let count = amount.parse().map_err(|_| DataError::Malformed)?;
    Ok(Held::NonFungible {
        non_fungible_ids_count: count,
    })
}

#[cfg(test)]
#[path = "holders_tests.rs"]
mod tests;
