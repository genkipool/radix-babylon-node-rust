//! `/transaction/account-deposit-pre-validation`, against the mainnet Gateway's answers
//! (recorded 2026-12-26), over an index that holds what those answers say of each account.

use radix_common::address::AddressBech32Encoder;
use radix_common::data::scrypto::scrypto_encode;
use radix_common::prelude::{NonFungibleGlobalId, NonFungibleLocalId, ResourceAddress, XRD};
use radix_engine_interface::blueprints::account::ResourcePreference;
use radix_engine_interface::blueprints::resource::ResourceOrNonFungible;
use radixd_index_store::{first_seen_value, kv_entry_value, map_entry_key, substate_key};

use super::submit::{Api, EPOCH, TableRow};
use super::*;
use crate::http::parse::decode_address;

const ROUTE: &str = "/transaction/account-deposit-pre-validation";
const TIP: u64 = 600_000_000;
/// The version every row of the index is of.
const WRITTEN: u64 = 500;

fn recorded(part: &str) -> Vec<Value> {
    let file: Value = serde_json::from_str(include_str!("deposit_check.json")).unwrap();
    file[part].as_array().unwrap().clone()
}

fn entity(address: &Value) -> NodeId {
    decode_address(address.as_str().unwrap(), &NetworkDefinition::mainnet()).unwrap()
}

fn exists(node: &NodeId) -> TableRow {
    (
        Table::GlobalEntity,
        node.as_bytes().to_vec(),
        WRITTEN.to_be_bytes().to_vec(),
    )
}

fn resource(address: &Value) -> ResourceAddress {
    ResourceAddress::try_from(entity(address)).unwrap()
}

/// An entry of one of the account's collections, holding `value` or emptied.
fn entry(
    tables: (Table, Table),
    account: &NodeId,
    key: &[u8],
    value: Option<&[u8]>,
) -> [TableRow; 2] {
    let account = account.as_bytes();
    [
        (
            tables.0,
            [account, key].concat(),
            first_seen_value(WRITTEN, 0),
        ),
        (
            tables.1,
            map_entry_key(account, key, WRITTEN),
            kv_entry_value(value, false),
        ),
    ]
}

const PREFERENCES: (Table, Table) = (Table::ResourcePreference, Table::ResourcePreferenceEntry);
const DEPOSITORS: (Table, Table) = (Table::AuthorizedDepositor, Table::AuthorizedDepositorEntry);

/// The account's own substate, with the default rule of that number.
fn state(account: &NodeId, rule: u8) -> TableRow {
    // `FieldSubstate::V1 { payload: V1(AccountSubstate { default_deposit_rule }), lock: Unlocked }`.
    let substate = [
        0x5c, 0x22, 0, 1, 0x21, 2, 0x22, 0, 1, 0x21, 1, 0x22, rule, 0, 0x22, 0, 0,
    ];
    (
        Table::Substate,
        substate_key(account.as_bytes(), 64, &[0], WRITTEN),
        substate.to_vec(),
    )
}

fn badge_key(badge: &Value) -> Vec<u8> {
    let resource = resource(&badge["resource_address"]);
    let badge = match badge["non_fungible_id"].as_str() {
        None => ResourceOrNonFungible::Resource(resource),
        Some(id) => {
            let id: NonFungibleLocalId = id.parse().unwrap();
            ResourceOrNonFungible::NonFungible(NonFungibleGlobalId::new(resource, id))
        }
    };
    scrypto_encode(&badge).unwrap()
}

/// What the index holds when the Gateway gives `response` to `request`.
fn rows(request: &Value, response: &Value) -> Vec<TableRow> {
    let account = entity(&request["account_address"]);
    let factors = &response["deciding_factors"];
    let rule = match factors["default_deposit_rule"].as_str().unwrap() {
        "Accept" => 0,
        "Reject" => 1,
        "AllowExisting" => 2,
        other => panic!("{other}"),
    };
    let mut rows = vec![exists(&account), state(&account, rule)];
    for detail in factors["resource_specific_details"].as_array().unwrap() {
        let node = entity(&detail["resource_address"]);
        rows.push(exists(&node));
        if detail["vault_exists"] == true {
            let vault = super::node(EntityType::InternalFungibleVault, 1);
            let key = [account.as_bytes(), node.as_bytes(), vault.as_bytes()].concat();
            rows.push((Table::EntityVault, key, entity_vault_value(WRITTEN, 0)));
        }
        let preference = match detail["resource_preference_rule"].as_str() {
            None => continue,
            Some("Allowed") => ResourcePreference::Allowed,
            Some("Disallowed") => ResourcePreference::Disallowed,
            Some(other) => panic!("{other}"),
        };
        let key = scrypto_encode(&resource(&detail["resource_address"])).unwrap();
        let value = scrypto_encode(&preference).unwrap();
        rows.extend(entry(PREFERENCES, &account, &key, Some(&value)));
    }
    if let Some(authorized) = factors["is_badge_authorized_depositor"].as_bool() {
        let badge = &request["badge"];
        rows.push(exists(&entity(&badge["resource_address"])));
        if authorized {
            let unit = scrypto_encode(&()).unwrap();
            rows.extend(entry(DEPOSITORS, &account, &badge_key(badge), Some(&unit)));
        }
    }
    rows
}

fn api(rows: &[TableRow]) -> Api {
    Api::over(rows, (TIP, EPOCH), NetworkDefinition::mainnet(), &[None])
}

/// The answer, without what is the index's own (a page's ledger state, an error's trace).
async fn asked(api: &Api, body: String) -> (u16, Value) {
    let (status, mut answer) = api.post(ROUTE, body).await;
    if status == 200 {
        let state = answer.as_object_mut().unwrap().remove("ledger_state");
        assert_eq!(state.unwrap()["state_version"], TIP);
        return (status, answer);
    }
    let details = &answer["details"];
    let refusal =
        json!({"type": details["type"], "validation_errors": details["validation_errors"]});
    (status, refusal)
}

#[tokio::test]
async fn accounts_with_rules_are_answered_as_by_the_gateway() {
    let cases = recorded("accounts");
    let (mut rules, mut refused) = (std::collections::BTreeSet::new(), 0);
    for case in &cases {
        let api = api(&rows(&case["request"], &case["response"]));
        let answer = asked(&api, case["request"].to_string()).await;
        assert_eq!(answer, (200, case["response"].clone()));
        rules.insert(case["response"]["deciding_factors"]["default_deposit_rule"].to_string());
        refused += usize::from(case["response"]["allows_try_deposit_batch"] == false);
    }
    assert_eq!(rules.len(), 3, "every default rule is among the cases");
    assert!(refused > 0 && refused < cases.len());
}

/// An account that takes what it already holds, asked about XRD and about a resource it may
/// have a vault of.
#[tokio::test]
async fn an_account_that_allows_existing_takes_xrd_and_what_it_has_a_vault_of() {
    let edges = recorded("edges");
    let (mut request, _) = named(&edges, "nf badge");
    let badge = request.as_object_mut().unwrap().remove("badge").unwrap();
    let xrd = XRD.as_node_id();
    let xrd = AddressBech32Encoder::new(&NetworkDefinition::mainnet())
        .encode(xrd.as_bytes())
        .unwrap();
    let other = badge["resource_address"].clone();
    request["resource_addresses"] = json!([xrd, other]);
    for (vault, takes_other) in [(false, false), (true, true)] {
        let response = json!({
            "allows_try_deposit_batch": takes_other,
            "resource_specific_behaviour": [
                {"resource_address": xrd, "allows_try_deposit": true},
                {"resource_address": other, "allows_try_deposit": takes_other},
            ],
            "deciding_factors": {
                "default_deposit_rule": "AllowExisting",
                "resource_specific_details": [
                    {"resource_address": xrd, "vault_exists": false, "is_xrd": true},
                    {"resource_address": other, "vault_exists": vault, "is_xrd": false},
                ],
            },
        });
        let api = api(&rows(&request, &response));
        assert_eq!(asked(&api, request.to_string()).await, (200, response));
    }
}

/// An id is the badge only as the ledger writes it: `[AB]` reads as an id but is not `[ab]`.
#[tokio::test]
async fn an_id_written_another_way_is_not_the_badge() {
    let edges = recorded("edges");
    let (mut request, mut response) = named(&edges, "nf badge");
    request["badge"]["non_fungible_id"] = json!("[ab]");
    response["deciding_factors"]["is_badge_authorized_depositor"] = json!(true);
    let api = api(&rows(&request, &response));
    for (id, authorized) in [("[ab]", true), ("[AB]", false)] {
        request["badge"]["non_fungible_id"] = json!(id);
        let (status, answer) = asked(&api, request.to_string()).await;
        let factors = &answer["deciding_factors"];
        assert_eq!(
            (status, &factors["is_badge_authorized_depositor"]),
            (200, &json!(authorized)),
            "{id}"
        );
    }
}

/// A recorded odd request, and what it was answered.
fn named(edges: &[Value], name: &str) -> (Value, Value) {
    let edge = edges.iter().find(|e| e["name"] == name).unwrap();
    let request = serde_json::from_str(edge["request"].as_str().unwrap()).unwrap();
    (request, edge["response"].clone())
}

/// The index of the recorded odd requests: the one account they ask about.
fn edges_index(edges: &[Value]) -> Vec<TableRow> {
    ["nf badge", "two"]
        .iter()
        .map(|name| named(edges, name))
        .flat_map(|(request, response)| rows(&request, &response))
        .collect()
}

#[tokio::test]
async fn odd_requests_are_answered_as_by_the_gateway() {
    let edges = recorded("edges");
    assert!(edges.len() > 60);
    let api = api(&edges_index(&edges));
    for edge in &edges {
        let body = edge["request"].as_str().unwrap().to_owned();
        let expected = (
            u16::try_from(edge["status"].as_u64().unwrap()).unwrap(),
            edge["response"].clone(),
        );
        assert_eq!(asked(&api, body).await, expected, "{}", edge["name"]);
    }
}

/// Where the Gateway fails with a 500 (docs/OFFICIAL-ISSUES.md, G2 and G9).
#[tokio::test]
async fn what_breaks_the_gateway_is_told_apart() {
    let edges = recorded("edges");
    let api = api(&edges_index(&edges));
    let (good, _) = named(&edges, "nf badge");
    let xrd = good["resource_addresses"][0].clone();
    let absent = "resource_rdx1t5ysjzgfpyysjzgfpyysjzgfpyysjzgfpyysjzgfpyysjzgf8h68hu";
    let upper = xrd.as_str().unwrap().to_uppercase();
    for (field, value, address) in [
        ("resource_addresses", json!([absent]), absent),
        ("resource_addresses", json!([xrd, absent]), absent),
        ("resource_addresses", json!([upper]), upper.as_str()),
        (
            "badge",
            json!({"badge_type": "ResourceBadge", "resource_address": absent}),
            absent,
        ),
    ] {
        let mut request = good.clone();
        request[field] = value;
        let (status, answer) = api.post(ROUTE, request.to_string()).await;
        assert_eq!(status, 404, "{request}");
        let details = json!({"type": "EntityNotFoundError", "address": address});
        assert_eq!(answer["details"], details);
    }
    let mut no_account = good.clone();
    no_account["account_address"] = Value::Null;
    let mut no_resource = good.clone();
    no_resource["badge"]["resource_address"] = Value::Null;
    for (request, path, words) in [
        (no_account, "AccountAddress", "Account Address"),
        (no_resource, "Badge.ResourceAddress", "Resource Address"),
    ] {
        let (status, answer) = asked(&api, request.to_string()).await;
        assert_eq!(status, 400);
        let errors = json!([{"path": path, "errors": [format!("'{words}' must not be empty.")]}]);
        assert_eq!(answer["validation_errors"], errors);
    }
}

/// A rule taken away leaves its last write, with no value.
#[tokio::test]
async fn rules_taken_away_count_no_more_and_rows_that_do_not_read_are_errors() {
    let edges = recorded("edges");
    let (request, response) = named(&edges, "nf badge");
    let request = &request;
    let account = entity(&request["account_address"]);
    let preference = scrypto_encode(&resource(&request["resource_addresses"][0])).unwrap();
    let badge = badge_key(&request["badge"]);
    let base = rows(request, &response);
    let with = |more: Vec<TableRow>| {
        let mut all = base.clone();
        all.extend(more);
        api(&all)
    };
    let mut gone = entry(PREFERENCES, &account, &preference, None).to_vec();
    gone.extend(entry(DEPOSITORS, &account, &badge, None));
    let (status, answer) = asked(&with(gone), request.to_string()).await;
    assert_eq!(status, 200);
    let factors = &answer["deciding_factors"];
    assert_eq!(factors["is_badge_authorized_depositor"], false);
    let detail = &factors["resource_specific_details"][0];
    assert!(detail.get("resource_preference_rule").is_none());

    let key = |key: &[u8]| [account.as_bytes(), key].concat();
    let own_state = state(&account, 0).1;
    for broken in [
        (Table::ResourcePreference, key(&preference), vec![1]),
        // A last write whose entry is missing.
        (
            Table::ResourcePreference,
            key(&preference),
            first_seen_value(7, 0),
        ),
        (Table::AuthorizedDepositor, key(&badge), vec![1]),
        (Table::Substate, own_state.clone(), vec![0x5c, 0]),
        // Emptied: no state at all.
        (Table::Substate, own_state, Vec::new()),
    ] {
        let (status, answer) = asked(&with(vec![broken]), request.to_string()).await;
        assert_eq!(
            (status, &answer["type"]),
            (500, &json!("InternalServerError"))
        );
    }
}
