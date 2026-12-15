use super::*;

/// Addresses the request validation lets through that still name no entity (an HRP of another
/// kind or of none, a mismatched entity byte, upper case, data of 29 or 31 bytes), on every
/// route with an address, and what the mainnet Gateway (1.10.7) answered for each
/// (`address-edges.jsonl.zst`, `address_edge_probe.py`). Where the Gateway fails with a 500
/// (data of 29 or 31 bytes; docs/OFFICIAL-ISSUES.md) the address names nothing, as the others.
#[test]
fn addresses_that_name_nothing_are_answered_as_the_gateway() {
    let lines = radixd_testdata::read(
        radixd_testdata::mainnet_dir().join("../gateway-mainnet/address-edges.jsonl.zst"),
    )
    .unwrap();
    let lines = String::from_utf8(lines).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let (store, _) = index(dir.path());
    with_server_on(store, NetworkDefinition::mainnet(), move |base| {
        let mut different = Vec::new();
        let mut fixed = 0;
        for line in lines.lines() {
            let case: Value = serde_json::from_str(line).unwrap();
            let route = case["route"].as_str().unwrap();
            let (status, mut answer) = post_to(base, route, &case["body"]);
            if let Some(a) = answer.as_object_mut() {
                a.remove("trace_id");
                a.remove("ledger_state");
            }
            let mut expected = (case["status"].as_u64().unwrap(), case["answer"].clone());
            if expected.0 == 500 {
                fixed += 1;
                let label = case["label"].as_str().unwrap();
                let field = label.split(':').next().unwrap();
                let given = match field {
                    "addresses" => None,
                    _ if route.ends_with("touched-at") => {
                        Some(case["body"]["account_lockers"][0][field].clone())
                    }
                    _ => Some(case["body"][field].clone()),
                };
                expected = match given {
                    None => (200, json!({"items": []})),
                    Some(address) => (
                        404,
                        json!({"code": 404, "message": "Entity not found",
                        "details": {"address": address, "type": "EntityNotFoundError"}}),
                    ),
                };
            }
            if (u64::from(status), answer.clone()) != expected {
                different.push(format!(
                    "{route} {}: {} {} / gateway {} {}",
                    case["label"], status, answer, expected.0, expected.1
                ));
            }
        }
        assert!(
            different.is_empty(),
            "{}\n{}",
            different.len(),
            different.join("\n")
        );
        assert_eq!((lines.lines().count(), fixed), (198, 40));
    });
}

/// Every odd body the mainnet Gateway was sent (`request-answers.jsonl`), now through the
/// routes: refused with the errors the Gateway listed, in its order; never a failure where
/// it read the body.
#[test]
fn odd_bodies_are_refused_on_their_routes_as_the_gateway_refused_them() {
    let lines = radixd_testdata::text("gateway-mainnet/request-answers.jsonl").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let (store, _) = index(dir.path());
    with_server_on(store, NetworkDefinition::mainnet(), move |base| {
        let mut different = Vec::new();
        for line in lines.lines() {
            let case: Value = serde_json::from_str(line).unwrap();
            let route = case["route"].as_str().unwrap();
            let (status, answer) = post_raw(base, route, case["body"].as_str().unwrap());
            let errors = &answer["details"]["validation_errors"];
            let same = match &case["errors"] {
                // Read: what follows depends on the index (this one has little history).
                Value::Null => status != 500,
                // Refused on resolving the state (path "?"): ledger-dependent too.
                listed if listed[0]["path"] == "?" => status == 400,
                listed => status == 400 && errors == listed,
            };
            if !same {
                different.push(format!("{route} {}: {status} {answer}", case["label"]));
            }
        }
        assert!(
            different.is_empty(),
            "{}\n{}",
            different.len(),
            different.join("\n")
        );
    });
}
