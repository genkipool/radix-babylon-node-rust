use super::*;

/// A transaction of the second version whose node tells none of the intents under it has none.
#[tokio::test]
async fn a_transaction_whose_node_tells_no_intents_under_it_has_none() {
    let recorded = recorded();
    let is_v2 =
        |case: &&Value| case["stream"]["transactions"][0]["ledger_transaction"]["type"] == "UserV2";
    let mut case = recorded.cases.iter().find(is_v2).unwrap().clone();
    let told = async |case: &Value| {
        let api = api_at(LATE, &recorded.rows, &answers(case));
        let (status, mut answer) = api.post(ROUTE, case["request"].to_string()).await;
        assert_eq!(status, 200, "{answer}");
        answer["transaction"]["subintent_details"].take()
    };
    assert_eq!(told(&case).await.as_array().unwrap().len(), 1);
    let intent = "/stream/transactions/0/ledger_transaction/notarized_transaction\
                  /signed_transaction_intent/transaction_intent/non_root_subintents";
    *case.pointer_mut(intent).unwrap() = Value::Null;
    let none = told(&case).await;
    assert!(none.as_array().is_none_or(Vec::is_empty), "{none}");
}
