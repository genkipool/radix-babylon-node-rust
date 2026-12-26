//! Cursors and pages: this index's own cursors (base64 of a row key), and the Gateway's offset
//! cursors and array slices, with base64 read as .NET reads it.

use base64::alphabet;
use base64::engine::general_purpose::{GeneralPurpose, GeneralPurposeConfig, STANDARD};
use base64::engine::{DecodePaddingMode, Engine};
use serde_json::Value;

use crate::newtonsoft::{Class, Ty, bind_whole};
use crate::shapes::field;

/// A cursor of this index's: its bytes in base64, a text the Gateway's `Base64` rule takes.
pub(crate) fn cursor_text(bytes: &[u8]) -> String {
    STANDARD.encode(bytes)
}

/// The bytes of a cursor [`cursor_text`] wrote (`None` for any other text).
pub(crate) fn cursor_bytes(cursor: &str) -> Option<Vec<u8>> {
    STANDARD.decode(cursor).ok()
}

/// Base64 as .NET's `Convert.FromBase64String` reads it: the standard alphabet, padded, with
/// whitespace anywhere left out and stray bits after the last byte ignored.
pub(crate) fn dotnet_base64(text: &str) -> Option<Vec<u8>> {
    const LENIENT: GeneralPurpose = GeneralPurpose::new(
        &alphabet::STANDARD,
        GeneralPurposeConfig::new()
            .with_decode_allow_trailing_bits(true)
            .with_decode_padding_mode(DecodePaddingMode::RequireCanonical),
    );
    let compact: String = text
        .chars()
        .filter(|c| !matches!(c, ' ' | '\t' | '\r' | '\n'))
        .collect();
    LENIENT.decode(compact).ok()
}

/// A cursor's fields, as the Gateway's `FromBase64JsonOrDefault` reads them into `class`: `None` for
/// no cursor, a blank one, and one that is not base64 of a JSON object whose every field reads.
pub(crate) fn read_cursor(cursor: Option<&str>, class: &'static Class) -> Option<Value> {
    bind_whole(&dotnet_base64(cursor?)?, class)
}

const OFFSET: Class = Class {
    name: "OffsetCursor",
    creator: true,
    fields: &[field("o", Ty::Int32)],
};

/// The offset a cursor gives, as the Gateway reads its `OffsetCursor`
/// (`FromBase64JsonOrDefault`): 0 for no cursor, a blank one, or one whose JSON is not an
/// object with `"o"` a 32-bit number (or a string holding one); `None` when it is not base64
/// at all (the request's validator refuses it).
#[must_use]
pub(crate) fn read_offset(cursor: Option<&str>) -> Option<i32> {
    let Some(cursor) = cursor else {
        return Some(0);
    };
    dotnet_base64(cursor)?;
    let read = read_cursor(Some(cursor), &OFFSET);
    let offset = read.and_then(|read| i32::try_from(read.get("o")?.as_i64()?).ok());
    Some(offset.unwrap_or(0))
}

/// The Gateway's `OffsetCursor` for `offset`: base64 of `{"o":offset}`.
#[must_use]
pub(crate) fn offset_cursor(offset: i32) -> String {
    STANDARD.encode(format!("{{\"o\":{offset}}}"))
}

/// A page of `total` entries as the Gateway cuts it: the 1-based slice
/// `[offset + 1 : offset + limit]` of its array (Postgres: bounds outside the array are cut,
/// an empty one when they cross), the sums in 32 bits as C# adds them (wrapping). Gives the
/// items' range, the `total_count` written (0 when the page is empty: the Gateway takes it
/// from the first row read) and the next cursor while `offset + limit` is below that count.
#[must_use]
pub(crate) fn page_bounds(
    offset: i32,
    limit: i32,
    total: usize,
) -> (usize, usize, u64, Option<String>) {
    let len = i64::try_from(total).unwrap_or(i64::MAX);
    let lower = i64::from(offset.wrapping_add(1)).max(1);
    let upper = i64::from(offset.wrapping_add(limit)).min(len);
    let (start, end) = if upper < lower {
        (0, 0)
    } else {
        (
            usize::try_from(lower - 1).unwrap_or(0),
            usize::try_from(upper).unwrap_or(0),
        )
    };
    let count = if end > start { len } else { 0 };
    let next = offset.wrapping_add(limit);
    let next_cursor = (i64::from(next) < count).then(|| offset_cursor(next));
    (start, end, u64::try_from(count).unwrap_or(0), next_cursor)
}

/// A page cut from a whole list: (`total_count`, next cursor, items).
pub(crate) type Cut<T> = (u64, Option<String>, Vec<T>);

/// The page of `all` that [`page_bounds`] cuts, each entry told by `item`; `None` when it is
/// empty (the Gateway's queriers of such lists then return null: a 404).
///
/// # Errors
/// `item`'s.
pub(crate) fn cut_page<K, T, E>(
    all: &[K],
    (offset, limit): (i32, i32),
    item: impl Fn(&K) -> Result<T, E>,
) -> Result<Option<Cut<T>>, E> {
    let (start, end, total_count, next_cursor) = page_bounds(offset, limit, all.len());
    let cut = all.get(start..end).unwrap_or_default();
    let items = cut.iter().map(item).collect::<Result<Vec<_>, _>>()?;
    Ok((!items.is_empty()).then_some((total_count, next_cursor, items)))
}

/// `Convert.TryFromBase64String`'s check, which a request's cursor must pass: [`dotnet_base64`]
/// reads it.
pub(crate) fn is_base64(text: &str) -> bool {
    dotnet_base64(text).is_some()
}

#[cfg(test)]
#[path = "paging_tests.rs"]
mod tests;
