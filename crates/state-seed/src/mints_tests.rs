use super::*;

#[test]
fn data_moves_are_applied_a_chunk_at_a_time_and_the_rest_on_flush() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let rows: Vec<_> = (1u8..=3)
        .map(|n| (Table::NfData, vec![n, 0], vec![n]))
        .collect();
    store.seed(&rows).unwrap();
    let at = |n: u8, v: u8| store.lookup(Table::NfData, &[n, v]).unwrap();
    let mut moves = Moves::new(&store, 2);
    moves.push((Table::NfData, vec![1, 0], vec![1, 1])).unwrap();
    assert_eq!(at(1, 1), None, "below a chunk, nothing is written yet");
    moves.push((Table::NfData, vec![2, 0], vec![2, 1])).unwrap();
    assert_eq!((at(1, 1), at(2, 1)), (Some(vec![1]), Some(vec![2])));
    assert_eq!(at(1, 0), None);
    moves.push((Table::NfData, vec![3, 0], vec![3, 1])).unwrap();
    assert_eq!(at(3, 1), None);
    moves.flush().unwrap();
    assert_eq!((at(3, 0), at(3, 1)), (None, Some(vec![3])));
}
