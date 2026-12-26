use super::*;

/// The SDK's constructor takes parameters for a class with any required property.
#[test]
fn one_required_field_is_enough() {
    let (free, needed) = (field("a", STR), required("b", STR));
    assert!((!free.required) && needed.required);
    assert!(none_required(&[]));
    assert!(none_required(&[free, field("c", STR)]));
    assert!(!none_required(&[field("a", STR), needed]));
}
