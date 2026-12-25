//! `JsonSubtypes` reading a polymorphic class (`key_json`'s `ProgrammaticScryptoSborValue`, a
//! public key), as the Gateway's SDK has it: the object is loaded whole (`JObject.Load`, a repeated property keeping its last
//! value), its discriminator (`kind`, found in any case) is read as text, and the object is read again, with a
//! `JTokenReader` over it, as the subtype that text names exactly, or as the base type when it
//! names none. Paths in that second read start at the object; positions are the body's.

use super::super::dotnet::parse_enum;
use super::super::reader::{R, Reader, Replayed, Token, Val, format_message};
use super::{Binder, Class, Fail, Ty, net_text};
use serde_json::Value;

mod classes;

use classes::{BASE, KINDS, SUBTYPES};

/// A polymorphic class of the SDK and the classes its discriminator picks between.
#[derive(Debug)]
pub(crate) struct Family {
    /// The discriminator's JSON name.
    pub key: &'static str,
    /// What is read when the discriminator names no subtype.
    pub base: &'static Class,
    pub subtypes: &'static [(&'static str, Class)],
}

/// An enumeration of the SDK: its type's name, and its values' names and numbers.
#[derive(Debug)]
pub(crate) struct Names {
    pub name: &'static str,
    pub values: &'static [(&'static str, i64)],
}

pub(super) static SBOR: Family = Family {
    key: "kind",
    base: &BASE,
    subtypes: &SUBTYPES,
};
pub(super) static SBOR_KIND: Names = Names {
    name: "ProgrammaticScryptoSborValueKind",
    values: &KINDS,
};

/// Set (true) in a value read as the base type: one that named no subtype, which the toolkit
/// then cannot encode.
pub(crate) const BASE_MARK: &str = "$base";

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
    fn into_json(self) -> Value {
        match self {
            Self::Object { properties, .. } => Value::Object(
                properties
                    .into_iter()
                    .map(|(name, _, value)| (name, value.into_json()))
                    .collect(),
            ),
            Self::Array { items, .. } | Self::Constructor { items, .. } => {
                Value::Array(items.into_iter().map(Self::into_json).collect())
            }
            Self::Primitive(token) => match token.value {
                Val::Null => Value::Null,
                Val::Long(n) => Value::from(n),
                Val::Double(d) => Value::from(d),
                Val::Bool(b) => Value::Bool(b),
                Val::Str(s) | Val::Big(s) | Val::Date(_, s) => Value::String(s),
            },
        }
    }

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
    /// `JsonSubtypes.ReadJson`: null, or the object read as the subtype its discriminator names
    /// (see the module's note).
    pub(super) fn read_subtype(&mut self, family: &'static Family) -> R<Value> {
        match self.reader.token {
            Token::Null => Ok(Value::Null),
            Token::StartObject => {
                let Node::Object { at, properties } = self.load(true)? else {
                    unreachable!("an object loads as one");
                };
                let class = self.subtype(family, &properties);
                let mut tokens = Vec::new();
                Node::Object { at, properties }.flatten(&mut tokens);
                let mut again = Self {
                    reader: Reader::replay(tokens),
                    errors: Vec::new(),
                };
                let model = again.deserialize(class);
                self.errors.append(&mut again.errors);
                let mut model = model.unwrap_or(Value::Null);
                if let (true, Value::Object(map)) = (std::ptr::eq(class, family.base), &mut model) {
                    map.insert(BASE_MARK.into(), Value::Bool(true));
                }
                Ok(model)
            }
            // JsonSubtypes' own exceptions: their messages carry no place.
            Token::StartArray => Err(Fail {
                abort: false,
                serialization: true,
                message: format!(
                    "Impossible to read JSON array to fill type: {}",
                    family.base.name
                ),
            }),
            token => Err(Fail {
                abort: false,
                serialization: false,
                message: format!("Unrecognized token: {token}"),
            }),
        }
    }

    /// The class the object's discriminator names: its value read as text (an object or array there
    /// raises the reader's error, recorded, and names nothing), matched exactly.
    fn subtype(
        &mut self,
        family: &'static Family,
        properties: &[(String, (usize, usize), Node)],
    ) -> &'static Class {
        let kind = properties
            .iter()
            .find(|(name, ..)| name == family.key)
            .or_else(|| {
                properties
                    .iter()
                    .find(|(name, ..)| name.eq_ignore_ascii_case(family.key))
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
        text.and_then(|text| family.subtypes.iter().find(|(name, _)| *name == text))
            .map_or(family.base, |(_, class)| class)
    }

    /// `JObject.Load` (`JArray.Load`, a value): the value at the reader, whole, each token with
    /// its line information, comments left out and a repeated property replaced.
    /// `JContainer.ReadTokenFrom`: the root's first read failing is its own error; past it,
    /// the body ending anywhere inside is the end of content while loading the root, a
    /// `JObject` however deep the end falls. Comments are left out (`CommentHandling.Ignore`).
    fn load(&mut self, root: bool) -> R<Node> {
        let at = (self.reader.line_number(), self.reader.line_position());
        match self.reader.token {
            Token::StartObject => {
                let mut properties: Vec<(String, (usize, usize), Node)> = Vec::new();
                let mut first = root;
                loop {
                    if std::mem::take(&mut first) {
                        if !self.reader.read()? {
                            return Err(self
                                .reader
                                .reader_error("Error reading JObject from JsonReader."));
                        }
                    } else {
                        self.advance()?;
                    }
                    match self.reader.token {
                        Token::EndObject => return Ok(Node::Object { at, properties }),
                        Token::PropertyName => {
                            let name = self.reader.text_of_property();
                            let name_at = (self.reader.line_number(), self.reader.line_position());
                            self.advance()?;
                            while self.reader.token == Token::Comment {
                                self.advance()?;
                            }
                            let value = self.load(false)?;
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
                    self.advance()?;
                    match self.reader.token {
                        Token::EndArray => return Ok(Node::Array { at, items }),
                        Token::Comment => {}
                        _ => items.push(self.load(false)?),
                    }
                }
            }
            Token::StartConstructor => {
                let mut items = Vec::new();
                loop {
                    self.advance()?;
                    match self.reader.token {
                        Token::EndConstructor => return Ok(Node::Constructor { at, items }),
                        Token::Comment => {}
                        _ => items.push(self.load(false)?),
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

    /// The next token of the loaded object; the body ending there ends the load.
    fn advance(&mut self) -> R<()> {
        if self.reader.read()? {
            Ok(())
        } else {
            Err(self
                .reader
                .reader_error("Unexpected end of content while loading JObject."))
        }
    }

    /// `CreateJToken`: a value of type `Object`, as the JSON has it (text that looks like a date
    /// stays text).
    pub(super) fn read_json(&mut self) -> R<Value> {
        Ok(self.load(false)?.into_json())
    }

    /// `StringEnumConverter.ReadJson` for an enumeration that is not nullable.
    pub(super) fn read_enum(&mut self, names: &'static Names) -> R<Value> {
        let fail = |binder: &Self| {
            binder.reader.serialization_error(&format!(
                "Error converting value {} to type '{}'.",
                super::net_display(&binder.reader.value),
                Ty::Enum(names).type_name()
            ))
        };
        let number = match (&self.reader.token, &self.reader.value) {
            (Token::String, Val::Str(s)) => parse_enum(names.values, s).map_err(|()| fail(self))?,
            // `Enum.ToObject` keeps the low 32 bits.
            (Token::Integer, Val::Long(n)) => i64::from(*n as i32),
            (Token::Integer, _) => return Err(fail(self)),
            (token, _) => {
                return Err(self
                    .reader
                    .serialization_error(&format!("Unexpected token {token} when parsing enum.")));
            }
        };
        Ok(names
            .values
            .iter()
            .find(|(_, v)| *v == number)
            .map_or_else(|| Value::from(number), |(name, _)| Value::from(*name)))
    }
}
