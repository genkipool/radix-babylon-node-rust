//! `JsonSubtypes` reading a `ProgrammaticScryptoSborValue` (`key_json`), as the Gateway's SDK
//! has it: the object is loaded whole (`JObject.Load`, a repeated property keeping its last
//! value), its `kind` (found in any case) is read as text, and the object is read again, with a
//! `JTokenReader` over it, as the subtype that text names exactly, or as the base type when it
//! names none. Paths in that second read start at the object; positions are the body's.

use super::super::dotnet::parse_enum;
use super::super::reader::{R, Reader, Replayed, Token, Val, format_message};
use super::{Binder, Class, Fail, Field, Ty, net_text};
use serde_json::Value;

/// Set (true) in a value read as the base type: one that named no subtype, which the toolkit
/// then cannot encode.
pub const BASE_MARK: &str = "$base";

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

const fn opt(name: &'static str, ty: Ty) -> Field {
    Field {
        name,
        ty,
        required: false,
    }
}

const fn req(name: &'static str, ty: Ty) -> Field {
    Field {
        name,
        ty,
        required: true,
    }
}

const KIND: Field = req("kind", Ty::Kind);
const TYPE_NAME: Field = opt("type_name", Ty::Str);
const FIELD_NAME: Field = opt("field_name", Ty::Str);
const VALUES: Ty = Ty::List(&Ty::Sbor);

const BASE: Class = Class {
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
            fields: &[req("value", Ty::Str), KIND, TYPE_NAME, FIELD_NAME],
        }
    };
}

const MAP_ENTRY: Class = Class {
    name: "ProgrammaticScryptoSborValueMapEntry",
    creator: false,
    fields: &[req("key", Ty::Sbor), req("value", Ty::Sbor)],
};

/// The subtypes, by the `kind` that names each.
const SUBTYPES: [(&str, Class); 22] = [
    (
        "Array",
        Class {
            name: "ProgrammaticScryptoSborValueArray",
            creator: false,
            fields: &[
                req("element_kind", Ty::Kind),
                opt("element_type_name", Ty::Str),
                req("elements", VALUES),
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
            fields: &[req("value", Ty::Bool), KIND, TYPE_NAME, FIELD_NAME],
        },
    ),
    (
        "Bytes",
        Class {
            name: "ProgrammaticScryptoSborValueBytes",
            creator: false,
            fields: &[
                req("element_kind", Ty::Kind),
                opt("element_type_name", Ty::Str),
                req("hex", Ty::Str),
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
                req("variant_id", Ty::Str),
                opt("variant_name", Ty::Str),
                req("fields", VALUES),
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
                req("key_kind", Ty::Kind),
                req("value_kind", Ty::Kind),
                opt("key_type_name", Ty::Str),
                opt("value_type_name", Ty::Str),
                req("entries", Ty::List(&Ty::Obj(&MAP_ENTRY))),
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
            fields: &[req("fields", VALUES), KIND, TYPE_NAME, FIELD_NAME],
        },
    ),
    ("U128", text_value!("ProgrammaticScryptoSborValueU128")),
    ("U16", text_value!("ProgrammaticScryptoSborValueU16")),
    ("U32", text_value!("ProgrammaticScryptoSborValueU32")),
    ("U64", text_value!("ProgrammaticScryptoSborValueU64")),
    ("U8", text_value!("ProgrammaticScryptoSborValueU8")),
];

/// A loaded token tree with each token's line information.
enum Node {
    Object {
        at: (usize, usize),
        properties: Vec<(String, (usize, usize), Node)>,
    },
    Array {
        at: (usize, usize),
        items: Vec<Node>,
    },
    Constructor {
        at: (usize, usize),
        items: Vec<Node>,
    },
    Primitive(Replayed),
}

impl Node {
    fn flatten(self, out: &mut Vec<Replayed>) {
        let token = |token, value, (line, position): (usize, usize)| Replayed {
            token,
            value,
            line,
            position,
        };
        match self {
            Self::Object { at, properties } => {
                out.push(token(Token::StartObject, Val::Null, at));
                for (name, name_at, value) in properties {
                    out.push(token(Token::PropertyName, Val::Str(name), name_at));
                    value.flatten(out);
                }
                out.push(token(Token::EndObject, Val::Null, at));
            }
            Self::Array { at, items } => {
                out.push(token(Token::StartArray, Val::Null, at));
                for item in items {
                    item.flatten(out);
                }
                out.push(token(Token::EndArray, Val::Null, at));
            }
            Self::Constructor { at, items } => {
                out.push(token(Token::StartConstructor, Val::Null, at));
                for item in items {
                    item.flatten(out);
                }
                out.push(token(Token::EndConstructor, Val::Null, at));
            }
            Self::Primitive(replayed) => out.push(replayed),
        }
    }
}

impl Binder {
    /// `JsonSubtypes.ReadJson` for `ProgrammaticScryptoSborValue`: null, or the object read as
    /// the subtype its `kind` names (see the module's note).
    pub(super) fn read_sbor(&mut self) -> R<Value> {
        match self.reader.token {
            Token::Null => Ok(Value::Null),
            Token::StartObject => {
                let Node::Object { at, properties } = self.load()? else {
                    unreachable!("an object loads as one");
                };
                let class = self.subtype(&properties);
                let mut tokens = Vec::new();
                Node::Object { at, properties }.flatten(&mut tokens);
                let mut again = Self {
                    reader: Reader::replay(tokens),
                    errors: Vec::new(),
                };
                let model = again.deserialize(class);
                self.errors.append(&mut again.errors);
                let mut model = model.unwrap_or(Value::Null);
                if let (true, Value::Object(map)) = (std::ptr::eq(class, &BASE), &mut model) {
                    map.insert(BASE_MARK.into(), Value::Bool(true));
                }
                Ok(model)
            }
            // JsonSubtypes' own exceptions: their messages carry no place.
            Token::StartArray => Err(Fail {
                abort: false,
                serialization: true,
                message: "Impossible to read JSON array to fill type: ProgrammaticScryptoSborValue"
                    .into(),
            }),
            token => Err(Fail {
                abort: false,
                serialization: false,
                message: format!("Unrecognized token: {token}"),
            }),
        }
    }

    /// The class the object's `kind` names: its value read as text (an object or array there
    /// raises the reader's error, recorded, and names nothing), matched exactly.
    fn subtype(&mut self, properties: &[(String, (usize, usize), Node)]) -> &'static Class {
        let kind = properties
            .iter()
            .find(|(name, ..)| name == "kind")
            .or_else(|| {
                properties
                    .iter()
                    .find(|(name, ..)| name.eq_ignore_ascii_case("kind"))
            });
        let text = match kind {
            None => None,
            Some((_, _, Node::Primitive(token))) => match &token.value {
                Val::Null => None,
                Val::Str(s) => Some(s.clone()),
                other => Some(net_text(other)),
            },
            Some((name, _, node)) => {
                let (token, (line, position)) = match node {
                    Node::Object { at, .. } => (Token::StartObject, *at),
                    Node::Array { at, .. } => (Token::StartArray, *at),
                    Node::Constructor { at, .. } => (Token::StartConstructor, *at),
                    Node::Primitive(_) => unreachable!("matched above"),
                };
                let message = format_message(
                    name,
                    line,
                    position,
                    &format!("Error reading string. Unexpected token: {token}."),
                );
                self.errors.push((name.clone(), message));
                None
            }
        };
        text.and_then(|text| SUBTYPES.iter().find(|(kind, _)| *kind == text))
            .map_or(&BASE, |(_, class)| class)
    }

    /// `JObject.Load` (`JArray.Load`, a value): the value at the reader, whole, each token with
    /// its line information, comments left out and a repeated property replaced.
    fn load(&mut self) -> R<Node> {
        let at = (self.reader.line_number(), self.reader.line_position());
        match self.reader.token {
            Token::StartObject => {
                let mut properties: Vec<(String, (usize, usize), Node)> = Vec::new();
                loop {
                    if !self.reader.read()? {
                        return Err(self
                            .reader
                            .reader_error("Unexpected end of content while loading JObject."));
                    }
                    match self.reader.token {
                        Token::EndObject => return Ok(Node::Object { at, properties }),
                        Token::PropertyName => {
                            let name = self.reader.text_of_property();
                            let name_at = (self.reader.line_number(), self.reader.line_position());
                            if !self.reader.read()? {
                                return Err(self.reader.reader_error(
                                    "Unexpected end of content while loading JObject.",
                                ));
                            }
                            let value = self.load()?;
                            match properties.iter_mut().find(|(n, ..)| *n == name) {
                                Some(existing) => *existing = (name, name_at, value),
                                None => properties.push((name, name_at, value)),
                            }
                        }
                        _ => {}
                    }
                }
            }
            Token::StartArray => {
                let mut items = Vec::new();
                loop {
                    if !self.reader.read()? {
                        return Err(self
                            .reader
                            .reader_error("Unexpected end of content while loading JArray."));
                    }
                    match self.reader.token {
                        Token::EndArray => return Ok(Node::Array { at, items }),
                        Token::Comment => {}
                        _ => items.push(self.load()?),
                    }
                }
            }
            Token::StartConstructor => {
                let mut items = Vec::new();
                loop {
                    if !self.reader.read()? {
                        return Err(self.reader.reader_error(
                            "Unexpected end of content while loading JConstructor.",
                        ));
                    }
                    match self.reader.token {
                        Token::EndConstructor => return Ok(Node::Constructor { at, items }),
                        Token::Comment => {}
                        _ => items.push(self.load()?),
                    }
                }
            }
            token => Ok(Node::Primitive(Replayed {
                token,
                value: self.reader.value.clone(),
                line: at.0,
                position: at.1,
            })),
        }
    }

    /// `StringEnumConverter.ReadJson` for `ProgrammaticScryptoSborValueKind` (not nullable).
    pub(super) fn read_kind(&mut self) -> R<Value> {
        let fail = |binder: &Self| {
            binder.reader.serialization_error(&format!(
                "Error converting value {} to type '{}'.",
                super::net_display(&binder.reader.value),
                Ty::Kind.type_name()
            ))
        };
        let number = match (&self.reader.token, &self.reader.value) {
            (Token::String, Val::Str(s)) => parse_enum(&KINDS, s).map_err(|()| fail(self))?,
            // `Enum.ToObject` keeps the low 32 bits.
            (Token::Integer, Val::Long(n)) => i64::from(*n as i32),
            (Token::Integer, _) => return Err(fail(self)),
            (token, _) => {
                return Err(self
                    .reader
                    .serialization_error(&format!("Unexpected token {token} when parsing enum.")));
            }
        };
        Ok(KINDS
            .iter()
            .find(|(_, v)| *v == number)
            .map_or_else(|| Value::from(number), |(name, _)| Value::from(*name)))
    }
}
