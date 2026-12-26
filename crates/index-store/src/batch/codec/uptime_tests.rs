//! Rows of made-up epochs: their totals, and their bytes back.

use super::*;

fn row() -> UptimeRow {
    let mut row = UptimeRow {
        before: Uptime {
            made: 1000,
            missed: 7,
            epochs: 300,
        },
        ..UptimeRow::default()
    };
    // Row 2 holds epochs 512 to 767.
    row.set(767, 5, 0);
    row.set(512, 3, 1);
    row.set(600, 200, 129);
    row
}

fn total(made: u64, missed: u64, epochs: u64) -> Option<Uptime> {
    Some(Uptime {
        made,
        missed,
        epochs,
    })
}

#[test]
fn a_total_counts_the_epochs_up_to_the_one_asked() {
    let row = row();
    assert_eq!(row.up_to(2, 512), total(1003, 8, 301));
    assert_eq!(row.up_to(2, 599), total(1003, 8, 301));
    assert_eq!(row.up_to(2, 600), total(1203, 137, 302));
    assert_eq!(row.up_to(2, 767), total(1208, 137, 303));
    // Epoch 768 is the next row's first: all of this one's count.
    assert_eq!(row.up_to(2, 768), row.after());
    assert_eq!(row.after(), total(1208, 137, 303));
    assert_eq!(row.epochs(2).collect::<Vec<_>>(), [512, 600, 767]);
}

#[test]
fn setting_an_epoch_again_does_not_add_it_twice() {
    let mut again = row();
    again.set(600, 200, 129);
    assert_eq!(again, row());
    again.set(600, 1, 0);
    assert_eq!(again.after(), total(1009, 8, 303));
}

#[test]
fn a_total_past_64_bits_is_refused() {
    let mut row = row();
    row.before.made = u64::MAX;
    assert_eq!(row.after(), None);
}

#[test]
fn rows_and_keys_read_back() {
    let mut big = row();
    big.set(700, u64::MAX, 128);
    for row in [UptimeRow::default(), row(), big] {
        assert_eq!(UptimeRow::from_bytes(&row.to_bytes()), Some(row));
    }
    // 1000 and 300 take two bytes each, 7 one; then 512's place, 3 and 1.
    assert_eq!(
        row().to_bytes()[..8],
        [0xe8, 0x07, 0x07, 0xac, 0x02, 0, 3, 1]
    );
    let key = uptime_key(&[9; 30], uptime_row_of(767));
    assert_eq!(decode_uptime_key(&key), Some(([9; 30], 2)));
    assert_eq!(decode_uptime_key(&key[1..]), None);
    assert!(uptime_key(&[9; 30], 255) < uptime_key(&[9; 30], 256));
}

#[test]
fn malformed_rows_are_refused() {
    let bytes = row().to_bytes();
    assert_eq!(UptimeRow::from_bytes(&[]), None);
    assert_eq!(UptimeRow::from_bytes(&bytes[..bytes.len() - 1]), None);
    // A number of more than 64 bits, and one that never ends.
    let too_big = [&[0xff; 9][..], &[0x02, 0, 0]].concat();
    assert_eq!(UptimeRow::from_bytes(&too_big), None);
    assert_eq!(UptimeRow::from_bytes(&[0x80; 30]), None);
}
