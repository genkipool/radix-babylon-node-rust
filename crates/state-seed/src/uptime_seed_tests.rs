#![allow(clippy::unwrap_used, reason = "test")]

use super::*;

/// Simulated: the walk reads only what the seed itself wrote.
#[test]
fn a_row_that_does_not_read_is_refused() {
    let validator = [7; 30];
    let key = uptime_key(&validator, 0);
    for (key, value, refused) in [
        (vec![1], Vec::new(), "BadSubstateKey([1])".to_owned()),
        (
            key,
            vec![1],
            format!("{:?}", SeedError::Uptime(0, NodeId(validator))),
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path(), false).unwrap();
        let uptimes = Uptimes::start(&store).unwrap();
        store.seed(&[(Table::ValidatorEpoch, key, value)]).unwrap();
        let SeedFailure::Rule(e) = uptimes.finish(false).unwrap_err() else {
            panic!("not a rule: {refused}");
        };
        assert_eq!(format!("{e:?}"), refused);
    }
}
