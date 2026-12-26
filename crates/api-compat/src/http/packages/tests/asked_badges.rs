//! `/extensions/entities-by-role-requirement/{page,lookup}` the whole way: genesis' own receipts,
//! indexed, answer what the mainnet Gateway listed.

use serde_json::json;

use super::*;

const PAGE: &str = "/extensions/entities-by-role-requirement/page";
const LOOKUP: &str = "/extensions/entities-by-role-requirement/lookup";

/// An answer's entities as (address, version).
fn told(answer: &Value) -> Vec<Value> {
    let entities = answer["entities"].as_array().unwrap();
    entities
        .iter()
        .map(|e| json!([e["entity_address"], e["first_seen_state_version"]]))
        .collect()
}

/// The 270 badges genesis' access rules ask for and the 525 entities that ask, as the Gateway
/// recorded in `role-badges.jsonl.zst` lists them: looked up 50 at a time, and in pages of 3.
#[test]
fn genesis_rules_are_found_as_the_mainnet_gateway_lists_them() {
    let path = radixd_testdata::mainnet_dir().join("../gateway-mainnet/role-badges.jsonl.zst");
    let recorded = String::from_utf8(radixd_testdata::read(path).unwrap()).unwrap();
    let cases: Vec<Value> = recorded
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let dir = tempfile::tempdir().unwrap();
    let store = genesis_index(dir.path());
    let (sender, seen) = std::sync::mpsc::channel();
    with_mainnet_server(store, move |base| {
        let mut entities = 0;
        for some in cases.chunks(50) {
            let asked: Vec<&Value> = some.iter().map(|case| &case["requirement"]).collect();
            let (status, answer) = post_to(base, LOOKUP, &json!({"requirements": asked}));
            assert_eq!(status, 200, "{answer}");
            let items = answer["items"].as_array().unwrap();
            assert_eq!(items.len(), some.len());
            for (item, case) in items.iter().zip(some) {
                let listed = case["entities"].as_array().unwrap();
                assert_eq!(item["requirement"], case["requirement"]);
                assert_eq!(&told(item), listed, "{}", case["requirement"]);
                assert_eq!(item["total_count"], listed.len());
                assert!(item.get("next_cursor").is_none(), "{item}");
                entities += listed.len();
            }
        }
        for case in &cases {
            let listed = case["entities"].as_array().unwrap();
            let mut request = case["requirement"].clone();
            request["limit_per_page"] = json!(3);
            for (page, part) in listed.chunks(3).enumerate() {
                let (status, answer) = post_to(base, PAGE, &request);
                assert_eq!(status, 200, "{request}: {answer}");
                assert_eq!(told(&answer), part, "{request}");
                assert_eq!(answer["total_count"], listed.len());
                let more = (page + 1) * 3 < listed.len();
                assert_eq!(answer.get("next_cursor").is_some(), more, "{request}");
                request["cursor"] = answer["next_cursor"].clone();
            }
        }
        sender.send((cases.len(), entities)).unwrap();
    });
    assert_eq!(seen.recv().unwrap(), (270, 525));
}
