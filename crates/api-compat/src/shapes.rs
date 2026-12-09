//! The Gateway reads each request body into a typed struct before it validates it: a field of
//! the wrong type, a field given twice, or a body that is not an object is refused there, with
//! the field's JSON path and the decoder's message (position included). These structs have the
//! same field types and names, so those refusals read the same here; what the fields mean is
//! checked afterwards, on the parsed value, by the routes. The structs bear the Gateway's
//! names, which its messages quote ("expected struct StateEntityFungiblesPageRequest").

use serde::de::{self, DeserializeOwned, IgnoredAny, Visitor};
use serde::{Deserialize, Deserializer};
use serde_json::Value;

/// Refusals: each a path ("" for the body itself) and a message.
pub type ShapeError = Vec<(String, String)>;

/// A route's request shape and the fields it requires, in the order the Gateway reports them
/// missing.
pub trait Shape: DeserializeOwned {
    const REQUIRED: &'static [&'static str];
}

/// The body as JSON, once it has the route's shape `T` and its required fields.
///
/// # Errors
/// The path and message of the first field that does not fit, or of every required field
/// missing, as the Gateway words them.
pub fn read<T: Shape>(body: &[u8]) -> Result<Value, ShapeError> {
    let one = |path: String, message: String| vec![(path, message)];
    if body.iter().all(u8::is_ascii_whitespace) {
        return Err(one(
            String::new(),
            "A non-empty request body is required.".into(),
        ));
    }
    let mut decoder = serde_json::Deserializer::from_slice(body);
    if let Err(e) = serde_path_to_error::deserialize::<_, T>(&mut decoder) {
        let path = e.path().to_string();
        // "." is the body itself; "?" a body that is not JSON at all.
        let path = if path == "." || path == "?" {
            String::new()
        } else {
            path
        };
        return Err(one(path, e.into_inner().to_string()));
    }
    let value: Value =
        serde_json::from_slice(body).map_err(|e| one(String::new(), e.to_string()))?;
    let (line, position) = closing_brace(body);
    let missing: ShapeError = T::REQUIRED
        .iter()
        .filter(|field| value.get(**field).is_none())
        .map(|field| {
            (
                (*field).to_owned(),
                format!(
                    "Required property '{field}' not found in JSON. Path '', line {line}, \
                     position {position}."
                ),
            )
        })
        .collect();
    if missing.is_empty() {
        Ok(value)
    } else {
        Err(missing)
    }
}

/// Where the body's closing brace is, as the Gateway's message gives it: its line from 1 and
/// its place in that line from 1.
fn closing_brace(body: &[u8]) -> (usize, usize) {
    let mut values = serde_json::Deserializer::from_slice(body).into_iter::<IgnoredAny>();
    let _ = values.next();
    let brace = values.byte_offset().saturating_sub(1);
    let before = body.get(..brace).unwrap_or(body);
    let line = 1 + before.iter().filter(|b| **b == b'\n').count();
    let start = before
        .iter()
        .rposition(|b| *b == b'\n')
        .map_or(0, |i| i + 1);
    (line, brace - start + 1)
}

/// `at_ledger_state`.
#[derive(Debug, Deserialize)]
#[expect(dead_code, reason = "read only for its shape")]
struct LedgerStateSelector {
    state_version: Option<i64>,
    timestamp: Option<IgnoredAny>,
    epoch: Option<i64>,
    round: Option<i64>,
}

/// `aggregation_level`: a name in any case and with spaces around it, or a number (as a number
/// or as text); which numbers are levels is checked afterwards.
#[derive(Debug)]
struct Level;

impl<'de> Deserialize<'de> for Level {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(LevelVisitor)
    }
}

struct LevelVisitor;

impl Visitor<'_> for LevelVisitor {
    type Value = Level;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("an aggregation level")
    }

    fn visit_str<E: de::Error>(self, v: &str) -> Result<Level, E> {
        let name = v.trim();
        if name.eq_ignore_ascii_case("global")
            || name.eq_ignore_ascii_case("vault")
            || name.parse::<i64>().is_ok()
        {
            Ok(Level)
        } else {
            Err(E::custom(format!("requested value '{v}' was not found")))
        }
    }

    fn visit_i64<E: de::Error>(self, _: i64) -> Result<Level, E> {
        Ok(Level)
    }

    fn visit_u64<E: de::Error>(self, _: u64) -> Result<Level, E> {
        Ok(Level)
    }

    fn visit_f64<E: de::Error>(self, v: f64) -> Result<Level, E> {
        Err(E::custom(format!("value {v} is not an integer")))
    }

    fn visit_bool<E: de::Error>(self, v: bool) -> Result<Level, E> {
        Err(E::custom(format!(
            "unexpected {v} for an aggregation level"
        )))
    }
}

#[derive(Debug, Deserialize)]
#[expect(dead_code, reason = "read only for its shape")]
struct StateEntityFungiblesPageRequestOptIns {
    explicit_metadata: Option<Vec<String>>,
}

#[derive(Debug, Deserialize)]
#[expect(dead_code, reason = "read only for its shape")]
struct StateEntityNonFungiblesPageRequestOptIns {
    explicit_metadata: Option<Vec<String>>,
    #[serde(default)]
    non_fungible_include_nfids: bool,
}

#[derive(Debug, Deserialize)]
#[expect(dead_code, reason = "read only for its shape")]
struct StateEntityNonFungibleResourceVaultsPageOptIns {
    #[serde(default)]
    non_fungible_include_nfids: bool,
}

/// `/state/entity/page/fungibles`.
#[derive(Debug, Deserialize)]
#[expect(dead_code, reason = "read only for its shape")]
pub struct StateEntityFungiblesPageRequest {
    at_ledger_state: Option<LedgerStateSelector>,
    cursor: Option<String>,
    limit_per_page: Option<i32>,
    address: Option<String>,
    aggregation_level: Option<Level>,
    opt_ins: Option<StateEntityFungiblesPageRequestOptIns>,
}

/// `/state/entity/page/fungible-vaults`.
#[derive(Debug, Deserialize)]
#[expect(dead_code, reason = "read only for its shape")]
pub struct StateEntityFungibleResourceVaultsPageRequest {
    at_ledger_state: Option<LedgerStateSelector>,
    cursor: Option<String>,
    limit_per_page: Option<i32>,
    address: Option<String>,
    resource_address: Option<String>,
}

/// `/state/entity/page/non-fungibles`.
#[derive(Debug, Deserialize)]
#[expect(dead_code, reason = "read only for its shape")]
pub struct StateEntityNonFungiblesPageRequest {
    at_ledger_state: Option<LedgerStateSelector>,
    cursor: Option<String>,
    limit_per_page: Option<i32>,
    address: Option<String>,
    aggregation_level: Option<Level>,
    opt_ins: Option<StateEntityNonFungiblesPageRequestOptIns>,
}

/// `/state/entity/page/non-fungible-vaults`.
#[derive(Debug, Deserialize)]
#[expect(dead_code, reason = "read only for its shape")]
pub struct StateEntityNonFungibleResourceVaultsPageRequest {
    at_ledger_state: Option<LedgerStateSelector>,
    cursor: Option<String>,
    limit_per_page: Option<i32>,
    address: Option<String>,
    resource_address: Option<String>,
    opt_ins: Option<StateEntityNonFungibleResourceVaultsPageOptIns>,
}

/// `/state/entity/page/non-fungible-vault/ids`.
#[derive(Debug, Deserialize)]
#[expect(dead_code, reason = "read only for its shape")]
pub struct StateEntityNonFungibleIdsPageRequest {
    at_ledger_state: Option<LedgerStateSelector>,
    cursor: Option<String>,
    limit_per_page: Option<i32>,
    address: Option<String>,
    resource_address: Option<String>,
    vault_address: Option<String>,
}

/// `/state/non-fungible/location`.
#[derive(Debug, Deserialize)]
#[expect(dead_code, reason = "read only for its shape")]
pub struct StateNonFungibleLookupRequest {
    at_ledger_state: Option<LedgerStateSelector>,
    resource_address: Option<String>,
    non_fungible_ids: Option<Vec<String>>,
}

/// `/state/non-fungible/ids`.
#[derive(Debug, Deserialize)]
#[expect(dead_code, reason = "read only for its shape")]
pub struct StateNonFungibleIdsRequest {
    at_ledger_state: Option<LedgerStateSelector>,
    cursor: Option<String>,
    limit_per_page: Option<i32>,
    resource_address: Option<String>,
}

/// `/state/key-value-store/keys`.
#[derive(Debug, Deserialize)]
#[expect(dead_code, reason = "read only for its shape")]
pub struct StateKeyValueStoreKeysRequest {
    at_ledger_state: Option<LedgerStateSelector>,
    cursor: Option<String>,
    limit_per_page: Option<i32>,
    key_value_store_address: Option<String>,
}

#[derive(Debug, Deserialize)]
#[expect(dead_code, reason = "read only for its shape")]
struct StateKeyValueStoreDataRequestKeyItem {
    key_hex: Option<String>,
    key_json: Option<Value>,
}

/// `/state/key-value-store/data`.
#[derive(Debug, Deserialize)]
#[expect(dead_code, reason = "read only for its shape")]
pub struct StateKeyValueStoreDataRequest {
    at_ledger_state: Option<LedgerStateSelector>,
    key_value_store_address: Option<String>,
    keys: Option<Vec<Option<StateKeyValueStoreDataRequestKeyItem>>>,
}

/// `/state/entity/page/metadata`.
#[derive(Debug, Deserialize)]
#[expect(dead_code, reason = "read only for its shape")]
pub struct StateEntityMetadataPageRequest {
    at_ledger_state: Option<LedgerStateSelector>,
    cursor: Option<String>,
    limit_per_page: Option<i32>,
    address: Option<String>,
}

impl Shape for StateEntityMetadataPageRequest {
    const REQUIRED: &'static [&'static str] = &["address"];
}

/// `StateAccountResourcePreferencesPageRequest`.
#[derive(Debug, Deserialize)]
#[expect(dead_code, reason = "read only for its shape")]
pub struct StateAccountResourcePreferencesPageRequest {
    at_ledger_state: Option<LedgerStateSelector>,
    cursor: Option<String>,
    limit_per_page: Option<i32>,
    account_address: Option<String>,
}

impl Shape for StateAccountResourcePreferencesPageRequest {
    const REQUIRED: &'static [&'static str] = &["account_address"];
}

/// `StateAccountAuthorizedDepositorsPageRequest`.
#[derive(Debug, Deserialize)]
#[expect(dead_code, reason = "read only for its shape")]
pub struct StateAccountAuthorizedDepositorsPageRequest {
    at_ledger_state: Option<LedgerStateSelector>,
    cursor: Option<String>,
    limit_per_page: Option<i32>,
    account_address: Option<String>,
}

impl Shape for StateAccountAuthorizedDepositorsPageRequest {
    const REQUIRED: &'static [&'static str] = &["account_address"];
}

impl Shape for StateKeyValueStoreKeysRequest {
    const REQUIRED: &'static [&'static str] = &["key_value_store_address"];
}

impl Shape for StateKeyValueStoreDataRequest {
    const REQUIRED: &'static [&'static str] = &["key_value_store_address", "keys"];
}

impl Shape for StateNonFungibleIdsRequest {
    const REQUIRED: &'static [&'static str] = &["resource_address"];
}

impl Shape for StateEntityFungiblesPageRequest {
    const REQUIRED: &'static [&'static str] = &["address"];
}

impl Shape for StateEntityFungibleResourceVaultsPageRequest {
    const REQUIRED: &'static [&'static str] = &["address", "resource_address"];
}

impl Shape for StateEntityNonFungiblesPageRequest {
    const REQUIRED: &'static [&'static str] = &["address"];
}

impl Shape for StateEntityNonFungibleResourceVaultsPageRequest {
    const REQUIRED: &'static [&'static str] = &["address", "resource_address"];
}

impl Shape for StateEntityNonFungibleIdsPageRequest {
    const REQUIRED: &'static [&'static str] = &["address", "vault_address", "resource_address"];
}

impl Shape for StateNonFungibleLookupRequest {
    const REQUIRED: &'static [&'static str] = &["non_fungible_ids", "resource_address"];
}

#[derive(Debug, Deserialize)]
#[expect(dead_code, reason = "read only for its shape")]
struct StateEntityDetailsOptIns {
    #[serde(default)]
    ancestor_identities: bool,
    #[serde(default)]
    component_royalty_config: bool,
    #[serde(default)]
    component_royalty_vault_balance: bool,
    #[serde(default)]
    package_royalty_vault_balance: bool,
    #[serde(default)]
    non_fungible_include_nfids: bool,
    #[serde(default)]
    dapp_two_way_links: bool,
    #[serde(default)]
    native_resource_details: bool,
    explicit_metadata: Option<Vec<Option<String>>>,
}

/// `/state/entity/details`.
#[derive(Debug, Deserialize)]
#[expect(dead_code, reason = "read only for its shape")]
pub struct StateEntityDetailsRequest {
    at_ledger_state: Option<LedgerStateSelector>,
    opt_ins: Option<StateEntityDetailsOptIns>,
    addresses: Option<Vec<Option<String>>>,
    aggregation_level: Option<Level>,
}

impl Shape for StateEntityDetailsRequest {
    const REQUIRED: &'static [&'static str] = &["addresses"];
}
