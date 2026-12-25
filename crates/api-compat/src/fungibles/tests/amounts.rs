use super::*;

#[test]
fn amounts_are_exact_to_the_atto_and_a_sum_past_the_largest_is_refused() {
    let max = Decimal::MAX.to_string();
    // One atto and the largest balance come out as they are, no rounding.
    assert_eq!(
        global_amount(vec![row(2, 3, (5, 0), "0.000000000000000001", 9)]).unwrap(),
        "0.000000000000000001"
    );
    assert_eq!(
        global_amount(vec![row(2, 3, (5, 0), &max, 9)]).unwrap(),
        "3138550867693340381917894711603833208051.177722232017256447"
    );
    // Attos add exactly: 0.1 + 0.2 is 0.3, and 1 atto + 2 attos is 3 attos.
    assert_eq!(
        global_amount(vec![
            row(2, 3, (5, 0), "0.1", 9),
            row(2, 4, (6, 0), "0.2", 9)
        ])
        .unwrap(),
        "0.3"
    );
    assert_eq!(
        global_amount(vec![
            row(2, 3, (5, 0), "0.000000000000000001", 9),
            row(2, 4, (6, 0), "0.000000000000000002", 9)
        ])
        .unwrap(),
        "0.000000000000000003"
    );
    // Past the largest Decimal the sum is refused, never wrapped round to a negative.
    assert!(matches!(
        global_amount(vec![
            row(2, 3, (5, 0), &max, 9),
            row(2, 4, (6, 0), "0.000000000000000001", 9)
        ]),
        Err(FungiblesError::Overflow)
    ));
}
