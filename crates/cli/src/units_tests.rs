use super::{gigabytes, whole_gigabytes};

#[test]
fn sizes_are_shown_in_gigabytes() {
    assert_eq!(gigabytes(351_000_000_000), "351.00");
    assert_eq!(gigabytes(0), "0.00");
}

#[test]
fn gigabytes_are_cut_not_rounded() {
    assert_eq!(gigabytes(1_999_999_999), "1.99");
    assert_eq!(gigabytes(1_005_000_000), "1.00");
    assert_eq!(gigabytes(1_010_000_000), "1.01");
    assert_eq!(whole_gigabytes(999_999_999), 0);
    assert_eq!(whole_gigabytes(2_000_000_000), 2);
}
