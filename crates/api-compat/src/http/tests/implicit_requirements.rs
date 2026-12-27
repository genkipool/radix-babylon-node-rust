//! `/extensions/implicit-requirements/lookup`, against the mainnet Gateway's answers (recorded
//! 2026-12-26), over an index that holds the rows that following the ledger from genesis gave for
//! the badges asked for.

use radixd_index_store::{IMPLICIT_FROM_GENESIS, StandsFor, implicit_badge_value};

use super::submit::{Api, TableRow};
use super::*;

const LOOKUP: &str = "/extensions/implicit-requirements/lookup";
const SYSTEM: &str = "resource_rdx1nfxxxxxxxxxxsystxnxxxxxxxxx002683325037xxxxxxxxxsystxn";
const TIP: (u64, u64) = (580_130_000, 370_341);

fn recorded() -> Value {
    serde_json::from_str(include_str!("implicit_requirements.json")).unwrap()
}

/// The recorded rows: each badge's resource, its id and what the index holds of it.
pub(super) fn rows() -> Vec<TableRow> {
    let recorded = recorded();
    let rows = recorded["rows"].as_array().unwrap();
    let bytes = |part: &Value| hex::decode(part.as_str().unwrap()).unwrap();
    rows.iter()
        .map(|row| {
            let key = [bytes(&row[0]), bytes(&row[1])].concat();
            (Table::ImplicitBadge, key, bytes(&row[2]))
        })
        .collect()
}

fn api(mut rows: Vec<TableRow>, marked: bool) -> Api {
    if marked {
        let mark = IMPLICIT_FROM_GENESIS.to_vec();
        rows.push((Table::Checkpoint, mark, Vec::new()));
    }
    Api::over(&rows, TIP, NetworkDefinition::mainnet(), &[])
}

/// Every answer is the Gateway's, but for two it gets wrong (see docs/OFFICIAL-ISSUES.md): it
/// knows no id in brackets, and fails with a 500 on a null id of the system's badge.
#[tokio::test]
async fn it_answers_and_refuses_as_the_gateway() {
    let api = api(rows(), true);
    let recorded = recorded();
    let (mut kinds, mut bracketed, mut failed) = (std::collections::BTreeSet::new(), 0, 0);
    for case in recorded["cases"].as_array().unwrap() {
        let request = case["request"].as_str().unwrap();
        let (status, mut answer) = api.post(LOOKUP, request.to_owned()).await;
        answer.as_object_mut().unwrap().remove("trace_id");
        if case["status"] == 500 {
            let unknown = json!({"requirement": {"resource_address": SYSTEM}});
            assert_eq!(status, 200, "{request}: {answer}");
            assert_eq!(answer, json!({"resolved_requirements": [unknown]}));
            failed += 1;
            continue;
        }
        let items = answer.get_mut("resolved_requirements");
        if let Some(items) = items.and_then(Value::as_array_mut) {
            for item in items {
                let id = item["requirement"]["non_fungible_id"].as_str();
                let in_brackets = id.is_some_and(|id| id.starts_with('['));
                let item = item.as_object_mut().unwrap();
                if in_brackets && item.remove("resolved").is_some() {
                    bracketed += 1;
                }
                if let Some(resolved) = item.get("resolved") {
                    kinds.insert(resolved["type"].as_str().unwrap().to_owned());
                }
            }
        }
        assert_eq!(answer, case["answer"], "{request}");
        assert_eq!(json!(status), case["status"], "{request}");
    }
    assert_eq!((bracketed, failed), (1, 1));
    assert_eq!(kinds.len(), 7, "{kinds:?}");
}

/// The id as every other route writes it stands for the same.
#[tokio::test]
async fn an_id_in_brackets_is_the_same_badge() {
    let api = api(rows(), true);
    let recorded = recorded();
    let whole = &recorded["cases"][0];
    let expected = whole["answer"]["resolved_requirements"].as_array().unwrap();
    let mut request: Value = serde_json::from_str(whole["request"].as_str().unwrap()).unwrap();
    for asked in request["requirements"].as_array_mut().unwrap() {
        let id = asked["non_fungible_id"].as_str().unwrap();
        asked["non_fungible_id"] = json!(format!("[{id}]"));
    }
    let (status, answer) = api.post(LOOKUP, request.to_string()).await;
    assert_eq!(status, 200, "{answer}");
    let told = answer["resolved_requirements"].as_array().unwrap();
    assert_eq!(told.len(), expected.len());
    for ((told, expected), asked) in told
        .iter()
        .zip(expected)
        .zip(request["requirements"].as_array().unwrap())
    {
        assert_eq!(told["resolved"], expected["resolved"]);
        assert_eq!(&told["requirement"], asked);
    }
    // Only a whole pair of brackets, and only lower case.
    let asked = &expected[0]["requirement"];
    let id = asked["non_fungible_id"].as_str().unwrap();
    let odd = [
        format!("[{id}"),
        format!("{id}]"),
        format!("[[{id}]]"),
        format!("[{}]", id.to_uppercase()),
        "[]".to_owned(),
    ];
    for id in odd {
        let one = json!({"resource_address": asked["resource_address"], "non_fungible_id": id});
        let (_, answer) = api
            .post(LOOKUP, json!({"requirements": [one]}).to_string())
            .await;
        let unknown = json!({"resolved_requirements": [{"requirement": one}]});
        assert_eq!(answer, unknown);
    }
}

/// An index that may lack some says so, and never that a badge stands for nothing.
#[tokio::test]
async fn an_index_not_made_from_genesis_refuses() {
    let request = json!({"requirements": [{"resource_address": SYSTEM, "non_fungible_id": "#0#"}]});
    let api = api(rows(), false);
    let (status, body) = api.post(LOOKUP, request.to_string()).await;
    assert_eq!(status, 400, "{body}");
    let (_, errors) = refusal(&body);
    assert!(errors[0].contains("from genesis"), "{errors:?}");
}

/// A row that does not fit its badge is an error, not an answer.
#[tokio::test]
async fn a_row_of_another_kind_is_an_error() {
    let package = node(EntityType::GlobalPackage, 1).0;
    let mut rows = rows();
    for row in &mut rows {
        row.2 = match row.0 {
            Table::ImplicitBadge => implicit_badge_value(5, StandsFor::Blueprint(package, "x")),
            _ => continue,
        };
    }
    let recorded = recorded();
    let request: Value =
        serde_json::from_str(recorded["cases"][0]["request"].as_str().unwrap()).unwrap();
    let api = api(rows, true);
    for asked in request["requirements"].as_array().unwrap() {
        let resource = asked["resource_address"].as_str().unwrap();
        let fits = resource.contains("glcllr");
        let (status, _) = api
            .post(LOOKUP, json!({"requirements": [asked]}).to_string())
            .await;
        assert_eq!(status, if fits { 200 } else { 500 }, "{resource}");
    }
}
