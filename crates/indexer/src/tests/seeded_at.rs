//! The version an index was seeded at.
use super::*;

#[test]
fn the_seed_s_version_is_read_back_none_is_genesis_and_a_malformed_one_is_refused() {
    #![allow(clippy::unwrap_used, reason = "test")]
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    assert_eq!(seeded_at(&store).unwrap(), 0);
    for (value, expected) in [
        (7u64.to_be_bytes().to_vec(), Some(7)),
        (vec![1, 2, 3], None),
    ] {
        let row = (Table::Checkpoint, b"seeded_at".to_vec(), value);
        store.seed(&[row]).unwrap();
        let found = seeded_at(&store);
        match expected {
            Some(version) => assert_eq!(found.unwrap(), version),
            None => assert!(matches!(found, Err(PipelineError::BadCheckpoint))),
        }
    }
}
