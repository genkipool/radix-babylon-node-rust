//! `JsonSubtypes` reading a `ProgrammaticScryptoSborValue` (`key_json`), as the Gateway's SDK
//! has it: the object is loaded whole (`JObject.Load`, a repeated property keeping its last
//! value), its `kind` (found in any case) is read as text, and the object is read again, with a
//! `JTokenReader` over it, as the subtype that text names exactly, or as the base type when it
//! names none. Paths in that second read start at the object; positions are the body's.

use super::super::dotnet::parse_enum;
use super::super::reader::{R, Reader, Replayed, Token, Val, format_message};
use super::{Binder, Class, Fail, Ty, net_text};
use serde_json::Value;

mod classes;

use classes::{BASE, KINDS, SUBTYPES};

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
                let Node::Object { at, properties } = self.load(true)? else {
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
