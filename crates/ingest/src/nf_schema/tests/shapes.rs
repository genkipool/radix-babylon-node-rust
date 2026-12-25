use super::*;
use crate::nf_schema::blueprint_definition;

fn enum_of(discriminator: u8, fields: Vec<ScryptoValue>) -> ScryptoValue {
    ScryptoValue::Enum {
        discriminator,
        fields,
    }
}

fn bytes(value: &ScryptoValue) -> Vec<u8> {
    scrypto_encode(value).unwrap()
}

const ONE: ScryptoValue = ScryptoValue::U8 { value: 1 };

/// No real substate has these shapes (simulated data): each one is refused, never misread.
#[test]
fn values_of_the_wrong_shape_are_nothing() {
    // An entry whose `V1` holds no tuple.
    let no_tuple = bytes(&enum_of(0, vec![ONE]));
    assert_eq!(entry_value(&no_tuple), None);
    assert_eq!(entry_parts(&no_tuple), Err(NotAnEntry));
    // An entry whose value is neither `None` nor `Some`.
    let odd_option = bytes(&enum_of(
        0,
        vec![ScryptoValue::Tuple {
            fields: vec![enum_of(2, vec![]), enum_of(0, vec![])],
        }],
    ));
    assert_eq!(entry_parts(&odd_option), Err(NotAnEntry));
    // A blueprint definition that is not `V1`, or not versioned at all.
    assert_eq!(
        blueprint_definition(&entry(Some(enum_of(1, vec![ONE])))),
        None
    );
    assert_eq!(blueprint_definition(&entry(Some(ONE))), None);
    // An id type field that is not `V1`, holds no tuple, or whose payload is not an enum.
    assert_eq!(id_type(&bytes(&ONE)), None);
    assert_eq!(id_type(&bytes(&enum_of(0, vec![ONE]))), None);
    let payload_not_enum = enum_of(
        0,
        vec![ScryptoValue::Tuple {
            fields: vec![enum_of(0, vec![ONE])],
        }],
    );
    assert_eq!(id_type(&bytes(&payload_not_enum)), None);
}
