//! The rules of the transaction routes' requests.

use serde_json::Value;

use super::{Context, Failures};
use crate::newtonsoft::BASE_MARK;

/// `TransactionStreamMaxFilterCount`: how many filters `/stream/transactions` takes at once.
const MAX_STREAM_FILTERS: usize = 10;

/// Whether `text` is the hex of whole bytes (`HexValidator`).
pub(super) fn is_hex(text: &str) -> bool {
    text.len().is_multiple_of(2) && text.bytes().all(|b| b.is_ascii_hexdigit())
}

impl Failures {
    /// `NotEmpty` on a text.
    pub(crate) fn not_empty(&mut self, request: &Value, json: &str, path: &str, words: &str) {
        let text = request.get(json).and_then(Value::as_str);
        if text.is_none_or(|s| s.trim().is_empty()) {
            self.add(path, format!("'{words}' must not be empty."));
        }
    }

    /// `NotNull`.
    pub(crate) fn not_null(&mut self, request: &Value, json: &str, path: &str, words: &str) {
        if request.get(json).is_none_or(Value::is_null) {
            self.add(path, format!("'{words}' must not be empty."));
        }
    }

    /// `RuleForEach(...).Hex()`: null items pass.
    pub(crate) fn hex_items(&mut self, request: &Value, json: &str, path: &str, words: &str) {
        let items = request.get(json).and_then(Value::as_array);
        for (i, item) in items.into_iter().flatten().enumerate() {
            if item.as_str().is_some_and(|text| !is_hex(text)) {
                self.add(
                    &format!("{path}[{i}]"),
                    format!("'{words}' must be HEX-encoded value."),
                );
            }
        }
    }

    /// `NotEmpty().Hex()` on a text.
    pub(crate) fn hex_text(&mut self, request: &Value, json: &str, path: &str, words: &str) {
        self.not_empty(request, json, path, words);
        let hex = request.get(json).and_then(Value::as_str);
        if hex.is_some_and(|text| !is_hex(text)) {
            self.add(path, format!("'{words}' must be HEX-encoded value."));
        }
    }

    /// `InclusiveBetween(0, most)`.
    pub(crate) fn between(&mut self, value: i64, most: i64, (path, words): (&str, &str)) {
        if !(0..=most).contains(&value) {
            self.add(
                path,
                format!("'{words}' must be between 0 and {most}. You entered {value}."),
            );
        }
    }

    /// `NotEmpty` (a number is empty when it is 0) and `GreaterThanOrEqualTo(0)`.
    pub(crate) fn nonce(&mut self, value: i64) {
        if value == 0 {
            self.add("Nonce", "'Nonce' must not be empty.");
        } else if value < 0 {
            self.add("Nonce", "'Nonce' must be greater than or equal to '0'.");
        }
    }

    /// The validator of a public key's subtype. A key whose type is given as a number is read as
    /// the base type: the Gateway then fails with a 500, radixd says what is wrong.
    pub(crate) fn public_key(&mut self, path: &str, key: Option<&Value>) {
        let Some(key) = key.filter(|k| !k.is_null()) else {
            return;
        };
        if key.get(BASE_MARK).is_some() {
            self.add(
                &format!("{path}.KeyType"),
                "'Key Type' must be 'EcdsaSecp256k1' or 'EddsaEd25519'.",
            );
            return;
        }
        self.hex_text(key, "key_hex", &format!("{path}.KeyHex"), "Key Hex");
    }

    /// The validator of a depositor's badge's subtype. One whose type is given as a number, as null
    /// or in another case is read as the base type, which has no rules (and is no badge then).
    /// The Gateway fails with a 500 on a null resource; radixd says what is wrong.
    pub(crate) fn deposit_badge(&mut self, badge: Option<&Value>, cx: &Context<'_>) {
        let Some(badge) = badge.filter(|b| !b.is_null() && b.get(BASE_MARK).is_none()) else {
            return;
        };
        let path = "Badge.ResourceAddress";
        self.not_null(badge, "resource_address", path, "Resource Address");
        self.address_only(badge, "resource_address", path, cx);
        if badge["badge_type"] == "NonFungibleBadge" {
            self.not_empty(
                badge,
                "non_fungible_id",
                "Badge.NonFungibleId",
                "Non Fungible Id",
            );
        }
    }

    /// `IsInEnum()` on an enumeration that is not nullable: a value read as its name is one of
    /// its values, and one left out is 0.
    pub(crate) fn named(&mut self, object: &Value, json: &str, at: (&str, &str)) {
        let value = object.get(json);
        if !value.is_some_and(Value::is_string) {
            self.in_enum(value.and_then(Value::as_i64).unwrap_or(0), 0, at);
        }
    }

    /// One `events_filter` item: `NotNull`, then `StreamTransactionsRequestEventItemValidator`.
    pub(crate) fn event_filter(&mut self, path: &str, filter: &Value, cx: &Context<'_>) {
        if filter.is_null() {
            self.add(path, "'Events Filter' must not be empty.");
            return;
        }
        self.named(filter, "event", (&format!("{path}.Event"), "Event"));
        for (json, property) in [
            ("emitter_address", "EmitterAddress"),
            ("resource_address", "ResourceAddress"),
        ] {
            self.address_only(filter, json, &format!("{path}.{property}"), cx);
        }
    }

    /// `RuleFor(x => x.TotalFilterCount)`.
    pub(crate) fn filter_count(&mut self, filters: usize) {
        if filters > MAX_STREAM_FILTERS {
            self.add(
                "",
                format!(
                    "The overall number of filters applied ({filters}) must be less than or \
                     equal to {MAX_STREAM_FILTERS}."
                ),
            );
        }
    }

    /// `CompiledPreviewTransactionValidator`; a type given as a number, as in [`Self::public_key`].
    pub(crate) fn preview_transaction(&mut self, transaction: Option<&Value>) {
        let Some(transaction) = transaction.filter(|t| !t.is_null()) else {
            return;
        };
        if transaction.get(BASE_MARK).is_some() {
            self.add("PreviewTransaction.Type", "'Type' must be 'Compiled'.");
            return;
        }
        self.not_empty(
            transaction,
            "preview_transaction_hex",
            "PreviewTransaction.PreviewTransactionHex",
            "Preview Transaction Hex",
        );
    }
}
