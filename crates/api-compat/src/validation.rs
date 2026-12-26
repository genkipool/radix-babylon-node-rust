//! The Gateway's FluentValidation rules (C# 1.10.7, `RadixDlt.NetworkGateway.GatewayApi.Validators`),
//! run on a request once it has been read (see [`crate::newtonsoft`]).
//!
//! Each failure is a ModelState key (the property's path, `AtLedgerState.StateVersion`) and a
//! message. The messages are FluentValidation's defaults with the display name it derives from
//! the property ("'Limit Per Page' must be greater than '0'."), or the validators' own.

mod implicit;
mod transactions;

use crate::paging::is_base64;
use bech32::FromBase32;
use serde_json::Value;

/// `MaxPageSize`: the most ids or keys a lookup takes (and the most implicit requirements).
pub(crate) const MAX_PAGE_SIZE: usize = 100;
/// `StateEntityDetailsMaxPageSize`.
pub(crate) const MAX_DETAILS_ADDRESSES: usize = 20;

/// The Gateway's `ValidatorsUptimeMaxPageSize`.
pub(crate) const MAX_UPTIME_VALIDATORS: usize = 200;
/// `EntitiesByRoleRequirementLookupMaxRequestedRequirementsCount`.
pub(crate) const MAX_ROLE_REQUIREMENTS: usize = 50;
/// `TransactionAccountDepositPreValidationMaxResourceItems`.
pub(crate) const MAX_DEPOSIT_RESOURCES: usize = 20;
/// `ExplicitMetadataMaxItems`.
pub(crate) const MAX_EXPLICIT_METADATA: usize = 20;

/// What the rules need besides the request.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Context<'a> {
    /// The network's HRP suffix (`rdx`, `tdx_2_`).
    pub hrp_suffix: &'a str,
    /// Now, in milliseconds since 1970 (for "must not be in future").
    pub now_ms: i64,
}

/// The failures found so far, in the order the rules ran.
#[derive(Debug, Default)]
pub(crate) struct Failures(pub Vec<(String, String)>);

impl Failures {
    fn add(&mut self, key: &str, message: impl Into<String>) {
        self.0.push((key.to_owned(), message.into()));
    }

    /// `NotEmpty` and `RadixAddressValidator` on a required address (`json` its name in the
    /// request, `path` its property path, `words` its display name).
    pub(crate) fn address(
        &mut self,
        request: &Value,
        (json, path, words): (&str, &str, &str),
        cx: &Context<'_>,
    ) {
        let value = request.get(json).and_then(Value::as_str);
        if value.is_none_or(|s| s.trim().is_empty()) {
            self.add(path, format!("'{words}' must not be empty."));
        }
        if let Some(address) = value {
            self.radix_address(path, address, cx);
        }
    }

    /// `RadixAddressValidator` alone (null passes).
    pub(crate) fn address_only(
        &mut self,
        request: &Value,
        json: &str,
        path: &str,
        cx: &Context<'_>,
    ) {
        if let Some(address) = request.get(json).and_then(Value::as_str) {
            self.radix_address(path, address, cx);
        }
    }

    /// `RadixAddressValidator`: a Bech32m address with data, of this network's HRP suffix.
    fn radix_address(&mut self, path: &str, address: &str, cx: &Context<'_>) {
        match decode_radix_address(address) {
            Some(hrp) if hrp.to_lowercase().ends_with(&cx.hrp_suffix.to_lowercase()) => {}
            Some(_) => self.add(
                path,
                format!(
                    "'{path}' doesn't belong to this network. Expected network Hrp suffix: {}",
                    cx.hrp_suffix
                ),
            ),
            None => self.add(
                path,
                format!("'{path}' must be a valid Bech32M-encoded RadixAddress."),
            ),
        }
    }

    /// `RuleFor(x => x.AtLedgerState).SetValidator(LedgerStateSelectorValidator)`.
    pub(crate) fn ledger_state(&mut self, request: &Value, cx: &Context<'_>) {
        self.selector(request.get("at_ledger_state"), "AtLedgerState", cx);
    }

    /// `LedgerStateSelectorValidator` on the selector at the property `base` (null passes).
    pub(crate) fn selector(&mut self, selector: Option<&Value>, base: &str, cx: &Context<'_>) {
        let Some(selector) = selector.filter(|v| v.is_object()) else {
            return;
        };
        let int = |k: &str| selector.get(k).and_then(Value::as_i64);
        let (version, epoch, round) = (int("state_version"), int("epoch"), int("round"));
        let timestamp = selector.get("timestamp").and_then(Value::as_str);
        if version.is_none() && timestamp.is_none() && epoch.is_none() {
            self.add(
                base,
                "The property was not either (A) missing; (B) with only a State Version; (C) with \
                 only a Timestamp; (D) with only an Epoch; or (E) with only an Epoch and Round",
            );
        }
        let null_when = |f: &mut Self, given: bool, path: &str, words: &str, by: &str| {
            if given {
                f.add(
                    &format!("{base}.{path}"),
                    format!("'{words}' must be null when '{by}' is defined."),
                );
            }
        };
        if let Some(v) = version {
            if v > 0 {
                null_when(
                    self,
                    timestamp.is_some(),
                    "Timestamp",
                    "Timestamp",
                    "state_version",
                );
                null_when(self, epoch.is_some(), "Epoch", "Epoch", "state_version");
                null_when(self, round.is_some(), "Round", "Round", "state_version");
            } else {
                self.add(
                    &format!("{base}.StateVersion"),
                    "'State Version' must be greater than '0'.",
                );
            }
        }
        if let Some(t) = timestamp {
            let future = crate::newtonsoft::date_ms(t).is_some_and(|ms| ms > cx.now_ms);
            if future {
                self.add(
                    &format!("{base}.Timestamp"),
                    "'Timestamp' must not be in future.",
                );
            } else {
                null_when(
                    self,
                    version.is_some(),
                    "StateVersion",
                    "State Version",
                    "timestamp",
                );
                null_when(self, epoch.is_some(), "Epoch", "Epoch", "timestamp");
                null_when(self, round.is_some(), "Round", "Round", "timestamp");
            }
        }
        if let Some(e) = epoch {
            if e > 0 {
                null_when(
                    self,
                    version.is_some(),
                    "StateVersion",
                    "State Version",
                    "epoch",
                );
                null_when(self, timestamp.is_some(), "Timestamp", "Timestamp", "epoch");
            } else {
                self.add(
                    &format!("{base}.Epoch"),
                    "'Epoch' must be greater than '0'.",
                );
            }
        }
        if let Some(r) = round {
            if r > 0 {
                null_when(
                    self,
                    version.is_some(),
                    "StateVersion",
                    "State Version",
                    "round",
                );
                null_when(self, timestamp.is_some(), "Timestamp", "Timestamp", "round");
                if epoch.is_none() {
                    self.add(
                        &format!("{base}.Epoch"),
                        "'Epoch' must not be null when 'round' is defined.",
                    );
                }
            } else {
                self.add(
                    &format!("{base}.Round"),
                    "'Round' must be greater than '0'.",
                );
            }
        }
    }

    /// `RuleFor(x => x.Cursor).Base64()`.
    pub(crate) fn cursor(&mut self, request: &Value) {
        if let Some(cursor) = request.get("cursor").and_then(Value::as_str)
            && !is_base64(cursor)
        {
            self.add("Cursor", "'Cursor' must be Base64-encoded value.");
        }
    }

    /// `PaginableRequestValidator`: a cursor wants a state version.
    pub(crate) fn paginable(&mut self, request: &Value) {
        let cursor = request.get("cursor").is_some_and(|c| !c.is_null());
        let version = request
            .get("at_ledger_state")
            .and_then(|s| s.get("state_version"))
            .is_some_and(|v| !v.is_null());
        if cursor && !version {
            self.add(
                "AtLedgerState",
                "AtLedgerState.StateVersion is required if cursor is provided",
            );
        }
    }

    /// `RuleFor(x => x.LimitPerPage).GreaterThan(0)`.
    pub(crate) fn limit(&mut self, request: &Value) {
        if request
            .get("limit_per_page")
            .and_then(Value::as_i64)
            .is_some_and(|n| n <= 0)
        {
            self.add("LimitPerPage", "'Limit Per Page' must be greater than '0'.");
        }
    }

    /// `RuleFor(x => x.AggregationLevel).IsInEnum()`.
    pub(crate) fn level(&mut self, request: &Value) {
        if let Some(n) = request.get("aggregation_level").and_then(Value::as_i64) {
            self.in_enum(n, 2, ("AggregationLevel", "Aggregation Level"));
        }
    }

    /// `IsInEnum()` on an enumeration of the values 1 to `last`.
    pub(crate) fn in_enum(&mut self, value: i64, last: i64, (path, words): (&str, &str)) {
        if !(1..=last).contains(&value) {
            self.add(
                path,
                format!("'{words}' has a range of values which does not include '{value}'."),
            );
        }
    }

    /// The opt-ins' `ExplicitMetadata` rule: at most 20 keys, each not blank and at most 100
    /// characters.
    pub(crate) fn explicit_metadata(&mut self, request: &Value) {
        let Some(keys) = request
            .get("opt_ins")
            .and_then(|o| o.get("explicit_metadata"))
            .and_then(Value::as_array)
        else {
            return;
        };
        if keys.len() > MAX_EXPLICIT_METADATA {
            self.add(
                "OptIns.ExplicitMetadata",
                format!(
                    "Maximum {MAX_EXPLICIT_METADATA} explicit metadata properties are allowed."
                ),
            );
        }
        for (i, key) in keys.iter().enumerate() {
            let path = format!("OptIns.ExplicitMetadata[{i}]");
            let text = key.as_str().unwrap_or_default();
            if text.trim().is_empty() {
                self.add(&path, "'Explicit Metadata' must not be empty.");
                continue;
            }
            let length = text.encode_utf16().count();
            if length > 100 {
                self.add(
                    &path,
                    format!(
                        "The length of 'Explicit Metadata' must be 100 characters or fewer. You \
                         entered {length} characters."
                    ),
                );
            }
        }
    }

    /// `NotEmpty`, then the count (1 to `max`), then each item: a list of ids, keys or
    /// addresses. `item` checks one (its path given).
    pub(crate) fn list(
        &mut self,
        request: &Value,
        (json, path, words): (&str, &str, &str),
        max: usize,
        mut item: impl FnMut(&mut Self, &str, &Value),
    ) {
        let items = match request.get(json).and_then(Value::as_array) {
            Some(items) if !items.is_empty() => items,
            _ => {
                self.add(path, format!("'{words}' must not be empty."));
                return;
            }
        };
        if items.len() > max {
            self.add(
                &format!("{path}.Count"),
                format!("'{words} Count' must be less than or equal to '{max}'."),
            );
        }
        for (i, value) in items.iter().enumerate() {
            item(self, &format!("{path}[{i}]"), value);
        }
    }

    /// `RuleForEach(...).NotEmpty()` on a list item.
    pub(crate) fn not_empty_item(&mut self, path: &str, words: &str, value: &Value) {
        if value.as_str().is_none_or(|s| s.trim().is_empty()) {
            self.add(path, format!("'{words}' must not be empty."));
        }
    }

    /// One `keys` item: `NotNull`, then `StateKeyValueStoreDataRequestKeyItemValidator`.
    pub(crate) fn key_item(&mut self, path: &str, value: &Value) {
        if value.is_null() {
            self.add(path, "'Keys' must not be empty.");
            return;
        }
        let hex = value.get("key_hex").and_then(Value::as_str);
        if let Some(hex) = hex
            && (!hex.len().is_multiple_of(2) || !hex.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            self.add(
                &format!("{path}.KeyHex"),
                "'Key Hex' must be HEX-encoded value.",
            );
        }
        if hex.is_none() && value.get("key_json").is_none_or(Value::is_null) {
            self.add(path, "Either key_hex or key_json must be not empty.");
        }
    }

    /// One `account_lockers` item: `NotEmpty`, then `AccountLockerAddressValidator` (each
    /// address `NotEmpty` and a `RadixAddressValidator`).
    pub(crate) fn locker_pair(&mut self, path: &str, value: &Value, cx: &Context<'_>) {
        if value.is_null() {
            self.add(path, "'Account Lockers' must not be empty.");
            return;
        }
        for (json, property, words) in [
            ("locker_address", "LockerAddress", "Locker Address"),
            ("account_address", "AccountAddress", "Account Address"),
        ] {
            let at = format!("{path}.{property}");
            self.address(value, (json, &at, words), cx);
        }
    }

    /// One `requirements` item: `NotEmpty`, then `EntitiesByRoleRequirementRequestRequirementValidator`
    /// (its resource address `NotEmpty` and a `RadixAddressValidator`).
    pub(crate) fn requirement(&mut self, path: &str, value: &Value, cx: &Context<'_>) {
        if value.is_null() {
            self.add(path, "'Requirements' must not be empty.");
            return;
        }
        let at = format!("{path}.ResourceAddress");
        self.address(value, ("resource_address", &at, "Resource Address"), cx);
    }

    /// One item of a list of addresses (`words` its display name): `NotNull`, then
    /// `RadixAddressValidator`.
    pub(crate) fn address_item(
        &mut self,
        (path, words): (&str, &str),
        value: &Value,
        cx: &Context<'_>,
    ) {
        match value.as_str() {
            None => self.add(path, format!("'{words}' must not be empty.")),
            Some(address) => self.radix_address(path, address, cx),
        }
    }
}

/// `RadixAddressCodec.Decode`: the HRP of a valid Bech32m address with data.
fn decode_radix_address(address: &str) -> Option<String> {
    let (hrp, data, variant) = bech32::decode(address).ok()?;
    let bytes = Vec::<u8>::from_base32(&data).ok()?;
    (!bytes.is_empty() && variant == bech32::Variant::Bech32m).then_some(hrp)
}

#[cfg(test)]
#[path = "validation_tests.rs"]
mod tests;
