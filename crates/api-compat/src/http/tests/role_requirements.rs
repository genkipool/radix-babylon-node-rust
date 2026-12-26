//! `/extensions/entities-by-role-requirement/{page,lookup}`, against the mainnet Gateway's answers
//! (recorded 2026-12-26), over an index that holds the entities those answers list, each at the
//! place that gives the cursors recorded.

use radix_common::prelude::scrypto_encode;
use radix_engine_interface::prelude::ResourceOrNonFungible;
use radixd_index_store::{BADGES_FROM_GENESIS, first_seen_order_key, u64_value};

use super::submit::{Api, TableRow};
use super::*;
use crate::http::parse::decode_address;
use crate::role_badges::asked_badge;

const PAGE: &str = "/extensions/entities-by-role-requirement/page";
const LOOKUP: &str = "/extensions/entities-by-role-requirement/lookup";
const XRD: &str = "resource_rdx1tknxxxxxxxxxradxrdxxxxxxxxx009923554798xxxxxxxxxradxrd";
const SYSTEM: &str = "resource_rdx1nfxxxxxxxxxxsystxnxxxxxxxxx002683325037xxxxxxxxxsystxn";
const TIP: (u64, u64) = (580_095_803, 370_334);

fn recorded() -> Value {
    serde_json::from_str(include_str!("role_requirements.json")).unwrap()
}

fn entity(address: &str) -> NodeId {
    decode_address(address, &NetworkDefinition::mainnet()).unwrap()
}

fn badge(asked: &Value) -> ResourceOrNonFungible {
    let resource = entity(asked["resource_address"].as_str().unwrap());
    asked_badge(&resource, asked["non_fungible_id"].as_str()).unwrap()
}

/// The recorded badges' rows, and the entities the requests name.
fn rows() -> Vec<TableRow> {
    let mut rows = Vec::new();
    let mut exists = |address: &str| {
        let key = entity(address).as_bytes().to_vec();
        rows.push((Table::GlobalEntity, key, u64_value(1)));
    };
    for name in [
        "vdrwnrxxxxxxxxx004365253834xxxxxxxxxvdrwnr",
        "glcllrxxxxxxxxx002350006550xxxxxxxxxglcllr",
        "pkcllrxxxxxxxxx003652646977xxxxxxxxxpkcllr",
    ] {
        exists(&format!("resource_rdx1nfxxxxxxxxxx{name}"));
    }
    exists(XRD);
    exists(SYSTEM);
    exists("component_rdx1cp7nxte4555p3s2n7wv3t3md9jurkulklch3q0jxgm2htgmtwasn8h");
    for asked in recorded()["badges"].as_array().unwrap() {
        let badge = scrypto_encode(&badge(asked)).unwrap();
        for (count, seen) in (1..).zip(asked["entities"].as_array().unwrap()) {
            let place = u32::try_from(seen[2].as_u64().unwrap()).unwrap();
            let entity = entity(seen[0].as_str().unwrap());
            let version = seen[1].as_u64().unwrap();
            let key = first_seen_order_key(&badge, version, place, entity.as_bytes());
            rows.push((Table::RoleBadgeOrder, key, u64_value(count)));
        }
    }
    rows
}

fn api(marked: bool) -> Api {
    let mut rows = rows();
    if marked {
        let mark = BADGES_FROM_GENESIS.to_vec();
        rows.push((Table::Checkpoint, mark, Vec::new()));
    }
    Api::over(&rows, TIP, NetworkDefinition::mainnet(), &[])
}

async fn ask(api: &Api, route: &str, request: &Value) -> (u16, Value) {
    api.post(route, request.to_string()).await
}

#[tokio::test]
async fn it_answers_and_refuses_as_the_gateway() {
    let api = api(true);
    let recorded = recorded();
    let cases = recorded["cases"].as_array().unwrap();
    assert_eq!(cases.len(), 61);
    for case in cases {
        let route = if case["route"] == "page" {
            PAGE
        } else {
            LOOKUP
        };
        let request = case["request"].as_str().unwrap();
        let (status, mut answer) = api.post(route, request.to_owned()).await;
        answer.as_object_mut().unwrap().remove("trace_id");
        assert_eq!(status, case["status"], "{request}: {answer}");
        assert_eq!(answer, case["answer"], "{request}");
    }
}

/// The Gateway lists each entity once for each time the badge is asked, and gives no cursor.
#[tokio::test]
async fn a_badge_asked_twice_is_told_twice_the_same() {
    let api = api(true);
    let one = json!({"resource_address": XRD});
    let other = json!({"resource_address": SYSTEM, "non_fungible_id": "#0#"});
    let (_, alone) = ask(&api, LOOKUP, &json!({"requirements": [one]})).await;
    let first = &alone["items"][0];
    assert_eq!(first["entities"].as_array().unwrap().len(), 20);
    assert_eq!(first["total_count"], 60);
    assert!(first["next_cursor"].is_string());
    let (status, answer) = ask(&api, LOOKUP, &json!({"requirements": [one, other, one]})).await;
    assert_eq!(status, 200);
    assert_eq!(&answer["items"][0], first);
    assert_eq!(&answer["items"][2], first);
    assert_eq!(answer["items"][1]["total_count"], 10);
}

/// The Gateway's -1 is an empty page; below it, the Gateway fails with a 500.
#[tokio::test]
async fn a_negative_limit_is_an_empty_page() {
    let api = api(true);
    for limit in [-1, -2, -5, i64::from(i32::MIN)] {
        let request = json!({"resource_address": XRD, "limit_per_page": limit});
        let answer = ask(&api, PAGE, &request).await;
        assert_eq!(answer, (200, json!({"total_count": 0, "entities": []})));
    }
}

/// Page after page, every entity once and in order.
#[tokio::test]
async fn the_cursor_goes_on_where_the_page_ended() {
    let api = api(true);
    let whole = json!({"resource_address": XRD});
    let (_, whole) = ask(&api, PAGE, &whole).await;
    let mut told = Vec::new();
    let mut cursor = Value::Null;
    for page in 0.. {
        assert!(page < 9, "it does not end");
        let request = json!({"resource_address": XRD, "limit_per_page": 7, "cursor": cursor});
        let (_, answer) = ask(&api, PAGE, &request).await;
        assert_eq!(answer["total_count"], 60);
        told.extend(answer["entities"].as_array().unwrap().clone());
        cursor = answer["next_cursor"].clone();
        if cursor.is_null() {
            break;
        }
    }
    assert_eq!(&Value::Array(told), &whole["entities"]);
}

/// An index that lacks part of the rules says so, and never gives a part of the list.
#[tokio::test]
async fn an_index_without_every_rule_refuses() {
    let api = api(false);
    let one = json!({"resource_address": XRD});
    for (route, request) in [
        (PAGE, one.clone()),
        (LOOKUP, json!({"requirements": [one]})),
    ] {
        let (status, body) = ask(&api, route, &request).await;
        assert_eq!(status, 400, "{body}");
        let (_, errors) = refusal(&body);
        assert!(errors[0].contains("from genesis"), "{errors:?}");
    }
}
