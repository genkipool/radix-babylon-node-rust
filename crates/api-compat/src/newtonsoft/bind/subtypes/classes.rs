//! The classes `JsonSubtypes` picks between for a `ProgrammaticScryptoSborValue`: the base
//! type and its 22 subtypes, by the `kind` that names each.

use super::super::{Class, Field, Ty};

/// `ProgrammaticScryptoSborValueKind`: names and values.
pub(super) const KINDS: [(&str, i64); 22] = [
    ("Bool", 1),
    ("I8", 2),
    ("I16", 3),
    ("I32", 4),
    ("I64", 5),
    ("I128", 6),
    ("U8", 7),
    ("U16", 8),
    ("U32", 9),
    ("U64", 10),
    ("U128", 11),
    ("String", 12),
    ("Enum", 13),
    ("Array", 14),
    ("Bytes", 15),
    ("Map", 16),
    ("Tuple", 17),
    ("Reference", 18),
    ("Own", 19),
    ("Decimal", 20),
    ("PreciseDecimal", 21),
    ("NonFungibleLocalId", 22),
];

/// An optional property.
macro_rules! opt {
    ($name:literal, $ty:expr) => {
        Field {
            name: $name,
            ty: $ty,
            required: false,
        }
    };
}

/// A required property.
macro_rules! req {
    ($name:literal, $ty:expr) => {
        Field {
            name: $name,
            ty: $ty,
            required: true,
        }
    };
}

const KIND: Field = req!("kind", Ty::Kind);
const TYPE_NAME: Field = opt!("type_name", Ty::Str);
const FIELD_NAME: Field = opt!("field_name", Ty::Str);
const VALUES: Ty = Ty::List(&Ty::Sbor);

pub(super) const BASE: Class = Class {
    name: "ProgrammaticScryptoSborValue",
    creator: false,
    fields: &[KIND, TYPE_NAME, FIELD_NAME],
};

/// A subtype whose own property is `value: string`.
macro_rules! text_value {
    ($name:literal) => {
        Class {
            name: $name,
            creator: false,
            fields: &[req!("value", Ty::Str), KIND, TYPE_NAME, FIELD_NAME],
        }
    };
}

const MAP_ENTRY: Class = Class {
    name: "ProgrammaticScryptoSborValueMapEntry",
    creator: false,
    fields: &[req!("key", Ty::Sbor), req!("value", Ty::Sbor)],
};

/// The subtypes, by the `kind` that names each.
pub(super) const SUBTYPES: [(&str, Class); 22] = [
    (
        "Array",
        Class {
            name: "ProgrammaticScryptoSborValueArray",
            creator: false,
            fields: &[
                req!("element_kind", Ty::Kind),
                opt!("element_type_name", Ty::Str),
                req!("elements", VALUES),
                KIND,
                TYPE_NAME,
                FIELD_NAME,
            ],
        },
    ),
    (
        "Bool",
        Class {
            name: "ProgrammaticScryptoSborValueBool",
            creator: false,
            fields: &[req!("value", Ty::Bool), KIND, TYPE_NAME, FIELD_NAME],
        },
    ),
    (
        "Bytes",
        Class {
            name: "ProgrammaticScryptoSborValueBytes",
            creator: false,
            fields: &[
                req!("element_kind", Ty::Kind),
                opt!("element_type_name", Ty::Str),
                req!("hex", Ty::Str),
                KIND,
                TYPE_NAME,
                FIELD_NAME,
            ],
        },
    ),
    (
        "Decimal",
        text_value!("ProgrammaticScryptoSborValueDecimal"),
    ),
    (
        "Enum",
        Class {
            name: "ProgrammaticScryptoSborValueEnum",
            creator: false,
            fields: &[
                req!("variant_id", Ty::Str),
                opt!("variant_name", Ty::Str),
                req!("fields", VALUES),
                KIND,
                TYPE_NAME,
                FIELD_NAME,
            ],
        },
    ),
    ("I128", text_value!("ProgrammaticScryptoSborValueI128")),
    ("I16", text_value!("ProgrammaticScryptoSborValueI16")),
    ("I32", text_value!("ProgrammaticScryptoSborValueI32")),
    ("I64", text_value!("ProgrammaticScryptoSborValueI64")),
    ("I8", text_value!("ProgrammaticScryptoSborValueI8")),
    (
        "Map",
        Class {
            name: "ProgrammaticScryptoSborValueMap",
            creator: false,
            fields: &[
                req!("key_kind", Ty::Kind),
                req!("value_kind", Ty::Kind),
                opt!("key_type_name", Ty::Str),
                opt!("value_type_name", Ty::Str),
                req!("entries", Ty::List(&Ty::Obj(&MAP_ENTRY))),
                KIND,
                TYPE_NAME,
                FIELD_NAME,
            ],
        },
    ),
    (
        "NonFungibleLocalId",
        text_value!("ProgrammaticScryptoSborValueNonFungibleLocalId"),
    ),
    ("Own", text_value!("ProgrammaticScryptoSborValueOwn")),
    (
        "PreciseDecimal",
        text_value!("ProgrammaticScryptoSborValuePreciseDecimal"),
    ),
    (
        "Reference",
        text_value!("ProgrammaticScryptoSborValueReference"),
    ),
    ("String", text_value!("ProgrammaticScryptoSborValueString")),
    (
        "Tuple",
        Class {
            name: "ProgrammaticScryptoSborValueTuple",
            creator: false,
            fields: &[req!("fields", VALUES), KIND, TYPE_NAME, FIELD_NAME],
        },
    ),
    ("U128", text_value!("ProgrammaticScryptoSborValueU128")),
    ("U16", text_value!("ProgrammaticScryptoSborValueU16")),
    ("U32", text_value!("ProgrammaticScryptoSborValueU32")),
    ("U64", text_value!("ProgrammaticScryptoSborValueU64")),
    ("U8", text_value!("ProgrammaticScryptoSborValueU8")),
];
