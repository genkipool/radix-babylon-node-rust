//! `/extensions/resource-holders/page`, against the mainnet Gateway's answers (recorded
//! 2026-12-26), over an index that holds the holders those answers list, in their order. A holder
//! without an address is one the answers only tell the amount of, in a cursor.

use radix_common::math::{Decimal, I192};
use radixd_index_store::{HOLDERS_KNOWN, holder_order_key, u64_value};

use super::submit::{Api, TableRow};
use super::*;
use crate::http::parse::decode_address;
use crate::paging::{cursor_text, dotnet_base64};

const PAGE: &str = "/extensions/resource-holders/page";
const XRD: &str = "resource_rdx1tknxxxxxxxxxradxrdxxxxxxxxx009923554798xxxxxxxxxradxrd";
const OWNERS: &str = "resource_rdx1nfxxxxxxxxxxvdrwnrxxxxxxxxx004365253834xxxxxxxxxvdrwnr";
const NOT_HELD: &str = "resource_rdx1nfxxxxxxxxxxsecpsgxxxxxxxxx004638826440xxxxxxxxxsecpsg";
const TIP: (u64, u64) = (580_126_835, 370_340);

fn recorded() -> Value {
    serde_json::from_str(include_str!("resource_holders.json")).unwrap()
}

fn entity(address: &str) -> NodeId {
    decode_address(address, &NetworkDefinition::mainnet()).unwrap()
}

fn attos(amount: &str) -> I192 {
    Decimal::try_from(amount).unwrap().attos()
}

/// A resource's rows: its count, and its holders, each as old as its place in `rows`.
fn held(resource: &str, count: u64, rows: &[Value]) -> Vec<TableRow> {
    let resource = entity(resource);
    let mut told = vec![(
        Table::HolderOrder,
        resource.as_bytes().to_vec(),
        u64_value(count),
    )];
    for (age, row) in (0..).zip(rows) {
        let holder = match row[0].as_str().unwrap() {
            "" => node(EntityType::GlobalAccount, 1),
            address => entity(address),
        };
        let amount = attos(row[1].as_str().unwrap()).to_le_bytes();
        let key = holder_order_key(resource.as_bytes(), amount, age, holder.as_bytes());
        let updated = u64_value(row[2].as_u64().unwrap());
        told.push((Table::HolderOrder, key, updated));
    }
    told
}

fn api(marked: bool) -> Api {
    let mut rows = Vec::new();
    for resource in [XRD, OWNERS, NOT_HELD] {
        let key = entity(resource).as_bytes().to_vec();
        rows.push((Table::GlobalEntity, key, u64_value(1)));
    }
    for (resource, list) in recorded()["holders"].as_object().unwrap() {
        let holders = list["rows"].as_array().unwrap();
        rows.extend(held(resource, list["count"].as_u64().unwrap(), holders));
    }
    if marked {
        rows.push((Table::Checkpoint, HOLDERS_KNOWN.to_vec(), Vec::new()));
    }
    Api::over(&rows, TIP, NetworkDefinition::mainnet(), &[])
}

async fn ask(api: &Api, request: &Value) -> (u16, Value) {
    api.post(PAGE, request.to_string()).await
}

fn item(resource: &str, row: &Value) -> Value {
    let mut item = json!({"holder_address": row[0], "last_updated_at_state_version": row[2]});
    if resource == XRD {
        item["type"] = json!("FungibleResource");
        item["amount"] = row[1].clone();
    } else {
        item["type"] = json!("NonFungibleResource");
        let count: u64 = row[1].as_str().unwrap().parse().unwrap();
        item["non_fungible_ids_count"] = json!(count);
    }
    item
}

/// A cursor's fields.
fn fields(cursor: &Value) -> Value {
    serde_json::from_slice(&dotnet_base64(cursor.as_str().unwrap()).unwrap()).unwrap()
}

/// Every page is the Gateway's, but for its cursor's text; what it fails with a 500 for is
/// refused (see docs/OFFICIAL-ISSUES.md).
#[tokio::test]
async fn it_answers_and_refuses_as_the_gateway() {
    let api = api(true);
    let recorded = recorded();
    let mut failed = 0;
    for case in recorded["cases"].as_array().unwrap() {
        let request = case["request"].as_str().unwrap();
        let (status, mut answer) = api.post(PAGE, request.to_owned()).await;
        answer.as_object_mut().unwrap().remove("trace_id");
        let Some(expected) = case["status"].as_u64() else {
            assert_eq!(status, 400, "{request}: {answer}");
            let (path, errors) = refusal(&answer);
            assert_eq!(path, "Cursor", "{request}");
            assert_eq!(errors, ["'Cursor' holds no number under 'b'."]);
            failed += 1;
            continue;
        };
        assert_eq!(u64::from(status), expected, "{request}: {answer}");
        let Some(page) = case["page"].as_array() else {
            assert_eq!(answer, case["answer"], "{request}");
            continue;
        };
        let request: Value = serde_json::from_str(request).unwrap();
        let resource = request["resource_address"].as_str().unwrap();
        let list = &recorded["holders"][resource];
        let rows = list["rows"].as_array().unwrap();
        let [from, len] = [0, 1].map(|n| usize::try_from(page[n].as_u64().unwrap()).unwrap());
        let (told, rest) = rows[from..].split_at(len);
        let told: Vec<_> = told.iter().map(|row| item(resource, row)).collect();
        assert_eq!(answer["items"], json!(told), "{request}");
        assert_eq!(answer["total_count"], list["count"], "{request}");
        let next = answer.get("next_cursor");
        assert_eq!(json!(next.is_some()), case["more"], "{request}");
        if let Some(next) = next {
            let amount = attos(rest[0][1].as_str().unwrap()).to_string();
            assert_eq!(fields(next)["b"], amount, "{request}");
        }
    }
    assert_eq!(failed, 7);
}

/// Page after page, every holder once and in order, however many hold the same.
#[tokio::test]
async fn the_cursor_goes_on_where_the_page_ended() {
    let api = api(true);
    let recorded = recorded();
    let rows = recorded["holders"][OWNERS]["rows"].as_array().unwrap();
    let whole: Vec<_> = rows.iter().map(|row| item(OWNERS, row)).collect();
    for limit in [1, 7, 245, 246] {
        let mut told = Vec::new();
        let mut cursor = Value::Null;
        loop {
            assert!(told.len() < whole.len(), "it does not end");
            let request =
                json!({"resource_address": OWNERS, "limit_per_page": limit, "cursor": cursor});
            let (_, answer) = ask(&api, &request).await;
            told.extend(answer["items"].as_array().unwrap().clone());
            cursor = answer["next_cursor"].clone();
            if cursor.is_null() {
                break;
            }
        }
        assert_eq!(told, whole, "{limit}");
    }
}

/// The Gateway's own cursor tells a row number, which means nothing here: the page starts at the
/// first of that amount, and leaves nobody out.
#[tokio::test]
async fn the_gateway_s_cursor_starts_at_its_amount() {
    let api = api(true);
    let asked = |cursor: &str| {
        let cursor = cursor_text(cursor.as_bytes());
        json!({"resource_address": OWNERS, "limit_per_page": 5, "cursor": cursor})
    };
    let three = "3000000000000000000";
    let first = ask(&api, &asked(&format!(r#"{{"b":"{three}"}}"#))).await;
    assert_eq!(first.1["items"][0]["non_fungible_ids_count"], 3);
    for id in ["777", "\"777\"", "99999999999", "-4"] {
        let same = ask(&api, &asked(&format!(r#"{{"id":{id},"b":"{three}"}}"#))).await;
        assert_eq!(same, first, "{id}");
    }
}

/// No page is longer than the Gateway's longest, 1000, whatever it asks; without a limit, 100.
#[tokio::test]
async fn a_page_has_at_most_a_thousand() {
    let enc = radix_common::address::AddressBech32Encoder::new(&NetworkDefinition::mainnet());
    let rows: Vec<_> = (0..1001)
        .map(|n| {
            let holder = node(EntityType::GlobalAccount, n);
            json!([enc.encode(holder.as_bytes()).unwrap(), "2", 9])
        })
        .collect();
    let mut table = held(XRD, 1001, &rows);
    table.push((
        Table::GlobalEntity,
        entity(XRD).as_bytes().to_vec(),
        u64_value(1),
    ));
    table.push((Table::Checkpoint, HOLDERS_KNOWN.to_vec(), Vec::new()));
    let api = Api::over(&table, TIP, NetworkDefinition::mainnet(), &[]);
    for (limit, told) in [
        (Value::Null, 100),
        (json!(999), 999),
        (json!(1000), 1000),
        (json!(1001), 1000),
        (json!(i32::MAX), 1000),
    ] {
        let request = json!({"resource_address": XRD, "limit_per_page": limit});
        let (_, answer) = ask(&api, &request).await;
        assert_eq!(answer["items"].as_array().unwrap().len(), told, "{limit}");
        assert!(answer["next_cursor"].is_string());
    }
}

/// An index that does not hold them says so, and never gives a part of the list.
#[tokio::test]
async fn an_index_without_the_holders_refuses() {
    let (status, body) = ask(&api(false), &json!({"resource_address": XRD})).await;
    assert_eq!(status, 400, "{body}");
    let (_, errors) = refusal(&body);
    assert!(errors[0].contains("who holds each resource"), "{errors:?}");
}
