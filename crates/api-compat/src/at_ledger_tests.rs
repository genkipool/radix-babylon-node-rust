use super::*;
use radixd_index_store::Store;
use radixd_index_store::Table;

const TIP: u64 = 30;

/// Rounds starting at 10 (epoch 5 round 1, 1000 ms), 13 (5/2, 2000), 20 (5/4, 2000: round 3
/// had no transaction, and the timestamp did not move), 25 (6/1, 3000); the tip is 30.
const ROUNDS: [(u64, u64, u64, i64); 4] = [
    (10, 5, 1, 1000),
    (13, 5, 2, 2000),
    (20, 5, 4, 2000),
    (25, 6, 1, 3000),
];

fn store(dir: &std::path::Path) -> Store {
    let store = Store::open(dir, true).unwrap();
    let rows: Vec<_> = ROUNDS
        .iter()
        .map(|&(version, epoch, round, ms)| {
            let info = RoundInfo {
                epoch,
                round,
                proposer_timestamp_ms: ms,
            };
            (
                Table::Round,
                version.to_be_bytes().to_vec(),
                info.to_bytes().to_vec(),
            )
        })
        .collect();
    store.seed(&rows).unwrap();
    store
}

fn gateway(text: &str) -> Result<u64, Unresolved> {
    Err(Unresolved::Gateway(text.into()))
}

#[test]
fn a_state_version_is_itself_up_to_the_tip() {
    let dir = tempfile::tempdir().unwrap();
    let store = store(dir.path());
    assert_eq!(resolve(&store.view(), At::Version(1), TIP), Ok(1));
    assert_eq!(resolve(&store.view(), At::Version(TIP), TIP), Ok(TIP));
    assert_eq!(
        resolve(&store.view(), At::Version(TIP + 1), TIP),
        gateway("State version is beyond the end of the known ledger")
    );
}

#[test]
fn a_timestamp_names_the_last_version_of_the_last_round_at_or_before_it() {
    let dir = tempfile::tempdir().unwrap();
    let store = store(dir.path());
    let at = |ms| resolve(&store.view(), At::Timestamp(ms), TIP);
    assert_eq!(at(1000), Ok(12));
    assert_eq!(at(1999), Ok(12));
    // Two rounds share 2000: the later one's last version, as the Gateway's ORDER BY
    // round_timestamp DESC, state_version DESC.
    assert_eq!(at(2000), Ok(24));
    assert_eq!(at(2999), Ok(24));
    assert_eq!(at(3000), Ok(TIP));
    assert_eq!(at(i64::MAX), Ok(TIP));
    assert!(matches!(at(999), Err(Unresolved::BeforeHistory(_))));
}

#[test]
fn a_timestamp_agrees_with_a_scan_of_every_version() {
    let dir = tempfile::tempdir().unwrap();
    let store = store(dir.path());
    let round_ms = |v: u64| ROUNDS.iter().rev().find(|r| r.0 <= v).map(|r| r.3).unwrap();
    for ms in 1000..=3100 {
        let scanned = (10..=TIP).filter(|&v| round_ms(v) <= ms).max().unwrap();
        assert_eq!(
            resolve(&store.view(), At::Timestamp(ms), TIP),
            Ok(scanned),
            "{ms}"
        );
    }
}

#[test]
fn an_epoch_and_round_names_the_round_s_first_version() {
    let dir = tempfile::tempdir().unwrap();
    let store = store(dir.path());
    let at = |e, r| resolve(&store.view(), At::EpochRound(e, r), TIP);
    assert_eq!(at(5, 1), Ok(10));
    assert_eq!(at(5, 2), Ok(13));
    assert_eq!(at(5, 4), Ok(20));
    assert_eq!(at(6, 1), Ok(25));
    assert_eq!(
        at(5, 3),
        gateway("Epoch 5 round 3 is beyond the end of the known ledger or invalid")
    );
    assert_eq!(
        at(6, 2),
        gateway("Epoch 6 round 2 is beyond the end of the known ledger or invalid")
    );
    assert!(matches!(at(4, 9), Err(Unresolved::BeforeHistory(_))));
}

#[test]
fn an_epoch_names_its_first_version() {
    let dir = tempfile::tempdir().unwrap();
    let store = store(dir.path());
    let at = |e| resolve(&store.view(), At::Epoch(e), TIP);
    assert_eq!(at(6), Ok(25));
    assert_eq!(
        at(7),
        gateway("Epoch 7 is beyond the end of the known ledger or invalid")
    );
    // Epoch 5 began before the first round the index keeps (5/1 at 10, not its start).
    assert!(matches!(at(5), Err(Unresolved::BeforeHistory(_))));
}

#[test]
fn without_rounds_nothing_but_a_version_resolves() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), true).unwrap();
    assert_eq!(resolve(&store.view(), At::Version(3), 5), Ok(3));
    assert_eq!(
        resolve(&store.view(), At::Timestamp(1), 5),
        Err(Unresolved::NoRounds)
    );
    assert_eq!(
        resolve(&store.view(), At::Epoch(1), 5),
        Err(Unresolved::NoRounds)
    );
}
