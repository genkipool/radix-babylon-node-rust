#![allow(clippy::unwrap_used, reason = "tests")]

/// Every transaction in the recorded details (`RADIXD_RECORDINGS`) has the Gateway's classes.
#[test]
fn recorded_transactions_have_the_gateways_classes() {
    let mut differ = Vec::new();
    crate::support_tests::each_recorded(
        "transaction__committed-details.jsonl.gz",
        |network, _, line| {
            let transaction = &line["response"]["transaction"];
            differ.extend(radixd_manifest::test_support::difference(
                &network.logical_name,
                transaction,
            ));
        },
    );
    assert!(differ.is_empty(), "{}\n{}", differ.len(), differ.join("\n"));
}
