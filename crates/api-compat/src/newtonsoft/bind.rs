//! `JsonSerializerInternalReader` for the Gateway's request types, and how
//! `NewtonsoftJsonInputFormatter` files each error it raises in the ModelState.

use super::dotnet::{double_to_int64, double_to_string, parse_enum, parse_integer};
use super::reader::{Fail, R, ReadType, Reader, Token, Val};
use serde_json::{Map, Value};

mod create;
mod populate;
mod subtypes;

pub(crate) use subtypes::{BASE_MARK, Family, Names};

/// A property's .NET type, as far as reading it goes.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Ty {
    /// `string`.
    Str,
    /// `int?`.
    Int32,
    /// `long?`.
    Int64,
    /// `int` (not nullable).
    Int,
    /// `long` (not nullable).
    Long,
    /// `bool` (not nullable).
    Bool,
    /// `DateTime?` (the value kept as its text).
    Date,
    /// A nullable enumeration, read by a `StringEnumConverter` (the value kept as its number).
    Choice(&'static Names),
    /// `List<T>`.
    List(&'static Ty),
    /// A model class.
    Obj(&'static Class),
    /// `ProgrammaticScryptoSborValue`, read by `JsonSubtypes` on `kind` (see `subtypes`).
    Sbor,
    /// `ProgrammaticScryptoSborValueKind` (not nullable), read by a `StringEnumConverter` (the
    /// value kept as its name, or its number when it names none).
    Kind,
    /// Another polymorphic class of the SDK, read by `JsonSubtypes` in the same way.
    Sub(&'static Family),
    /// Another enumeration (not nullable), read as `Kind` is.
    Enum(&'static Names),
    /// `Object`: whatever the JSON holds, as it is.
    Json,
}

/// A model class of the Gateway's SDK.
#[derive(Debug)]
pub(crate) struct Class {
    /// Its name in `RadixDlt.NetworkGateway.GatewayApiSdk.Model`.
    pub name: &'static str,
    /// Built by a constructor with parameters (no `[JsonConstructor]` default one): its
    /// properties are read before it is built, and an error in one ends the whole object.
    pub creator: bool,
    pub fields: &'static [Field],
}

/// A property: its JSON name, type, and whether it is `[DataMember(IsRequired = true)]`.
#[derive(Debug)]
pub(crate) struct Field {
    pub name: &'static str,
    pub ty: Ty,
    pub required: bool,
}

const MODEL: &str = "RadixDlt.NetworkGateway.GatewayApiSdk.Model.";

impl Ty {
    /// The .NET type's name, as `Type.ToString()` writes it.
    fn type_name(self) -> String {
        match self {
            Self::Str => "System.String".into(),
            Self::Int32 => "System.Nullable`1[System.Int32]".into(),
            Self::Int64 => "System.Nullable`1[System.Int64]".into(),
            Self::Int => "System.Int32".into(),
            Self::Long => "System.Int64".into(),
            Self::Json => "System.Object".into(),
            Self::Bool => "System.Boolean".into(),
            Self::Date => "System.Nullable`1[System.DateTime]".into(),
            Self::Choice(names) => format!("System.Nullable`1[{MODEL}{}]", names.name),
            Self::List(item) => format!("System.Collections.Generic.List`1[{}]", item.type_name()),
            Self::Obj(class) => format!("{MODEL}{}", class.name),
            Self::Sbor => format!("{MODEL}ProgrammaticScryptoSborValue"),
            Self::Kind => format!("{MODEL}ProgrammaticScryptoSborValueKind"),
            Self::Sub(family) => format!("{MODEL}{}", family.base.name),
            Self::Enum(names) => format!("{MODEL}{}", names.name),
        }
    }

    /// `GetExpectedDescription`.
    fn expected(self) -> &'static str {
        match self {
            Self::Obj(_) | Self::Sbor | Self::Sub(_) => "JSON object (e.g. {\"name\":\"value\"})",
            Self::List(_) => "JSON array (e.g. [1,2,3])",
            _ => "JSON primitive value (e.g. string, number, boolean, null)",
        }
    }

    fn nullable(self) -> bool {
        !matches!(
            self,
            Self::Bool | Self::Int | Self::Long | Self::Kind | Self::Enum(_)
        )
    }

    fn has_converter(self) -> bool {
        matches!(
            self,
            Self::Choice(_) | Self::Sbor | Self::Kind | Self::Sub(_) | Self::Enum(_)
        )
    }
}

/// The body read into `class`: the model as JSON (canonical property names, converted values,
/// nulls and unknown properties left out), or the ModelState errors (key, message) in the order
/// raised.
///
/// # Errors
/// Every error Newtonsoft raises reading the body, or "A non-empty request body is required."
/// when it holds no model.
pub(crate) fn bind(body: &[u8], class: &'static Class) -> Result<Value, Vec<(String, String)>> {
    let text = String::from_utf8_lossy(body);
    let mut binder = Binder {
        reader: Reader::new(&text),
        errors: Vec::new(),
    };
    let model = binder.deserialize(class);
    if !binder.errors.is_empty() {
        return Err(binder.errors);
    }
    match model {
        Some(Value::Object(model)) => Ok(Value::Object(model)),
        _ => Err(vec![(
            String::new(),
            "A non-empty request body is required.".into(),
        )]),
    }
}

/// `JsonConvert.DeserializeObject` of a text that holds `class` and nothing after it: the model as
/// [`bind`] gives it, `None` when there is none or anything in it does not read.
pub(crate) fn bind_whole(text: &[u8], class: &'static Class) -> Option<Value> {
    let mut binder = Binder {
        reader: Reader::new(&String::from_utf8_lossy(text)),
        errors: Vec::new(),
    };
    let model = binder.deserialize(class)?;
    let alone = binder.reader.nothing_left().ok()?;
    (binder.errors.is_empty() && alone && model.is_object()).then_some(model)
}

struct Binder {
    reader: Reader,
    errors: Vec<(String, String)>,
}

impl Binder {
    /// `Deserialize`: the root, any error there handled by giving no model.
    fn deserialize(&mut self, class: &'static Class) -> Option<Value> {
        let root = Ty::Obj(class);
        let read = self.reader.read_to_content().and_then(|any| {
            if any {
                self.create_value(root).map(Some)
            } else {
                Ok(None)
            }
        });
        match read {
            Ok(model) => model,
            Err(fail) => {
                if !fail.abort {
                    self.record(None, fail);
                }
                None
            }
        }
    }

    /// The input formatter's `ErrorHandler`: the key is the error's path, with the member (a
    /// property name) added for a `JsonSerializationException` unless the path already ends
    /// with it. An error already listed under the same key with the same text (the same failure
    /// met again while the error passes up, or a reader stuck at one place) is not listed again:
    /// in the 1 262 keys recorded from the Gateway none repeats a message, and `["a" "b"]` as
    /// strings lists its reader error once though Newtonsoft meets it twice before "Infinite loop
    /// detected" (recorded on mainnet, `reader nest …` cases).
    fn record(&mut self, member: Option<&str>, fail: Fail) {
        let mut path = self.reader.path();
        if let Some(member) = member.filter(|_| fail.serialization) {
            let add = if path.len() == member.len() {
                path != member
            } else if path.len() > member.len() {
                !path.ends_with(&format!(".{member}"))
                    && !path.ends_with(&format!("['{member}']"))
                    && !path.ends_with(&format!("[{member}]"))
            } else {
                true
            };
            if add {
                path = if path.is_empty() {
                    member.to_owned()
                } else {
                    format!("{path}.{member}")
                };
            }
        }
        if !self
            .errors
            .iter()
            .any(|(p, m)| *p == path && *m == fail.message)
        {
            self.errors.push((path, fail.message));
        }
    }

    /// `HandleError`: past the value that failed, back to `depth`.
    fn handle_error(&mut self, read_past: bool, depth: usize) -> R<()> {
        if read_past {
            self.reader.skip()?;
            while self.reader.depth() > depth {
                if !self.reader.read()? {
                    break;
                }
            }
        }
        Ok(())
    }

    /// `ThrowUnexpectedEndException`: recorded where it happens, not passed up.
    fn unexpected_end(&mut self, message: &str) {
        let fail = self.reader.serialization_error(message);
        self.record(None, fail);
    }

    /// `ReadForType`.
    fn read_for_type(&mut self, ty: Ty) -> R<bool> {
        let kind = match ty {
            _ if ty.has_converter() => return self.reader.read(),
            Ty::Str => ReadType::String,
            Ty::Int32 | Ty::Int => ReadType::Int32,
            Ty::Bool => ReadType::Boolean,
            Ty::Date => ReadType::DateTime,
            Ty::Int64 | Ty::Long => {
                let any = self.reader.read_to_content()?;
                if self.reader.token == Token::Undefined {
                    return Err(self.reader.reader_error(&format!(
                        "An undefined token is not a valid {}.",
                        ty.type_name()
                    )));
                }
                return Ok(any);
            }
            _ => return self.reader.read_to_content(),
        };
        self.reader.read_as(kind)?;
        Ok(self.reader.token != Token::None)
    }

    /// A converter's read (`StringEnumConverter` or `JsonSubtypes`), else `CreateValueInternal`.
    fn read_value(&mut self, ty: Ty) -> R<Value> {
        match ty {
            Ty::Choice(names) => self.read_choice(names),
            Ty::Sbor => self.read_subtype(&subtypes::SBOR),
            Ty::Kind => self.read_enum(&subtypes::SBOR_KIND),
            Ty::Sub(family) => self.read_subtype(family),
            Ty::Enum(names) => self.read_enum(names),
            Ty::Json => self.read_json(),
            _ => self.create_value(ty),
        }
    }
}

impl Reader {
    /// The current property's name.
    fn text_of_property(&self) -> String {
        match &self.value {
            Val::Str(s) => s.clone(),
            _ => self.text(),
        }
    }
}

/// `GetClosestMatchProperty`: the exact name, else one that differs only in case.
fn closest(class: &Class, name: &str) -> Option<usize> {
    class
        .fields
        .iter()
        .position(|f| f.name == name)
        .or_else(|| {
            class
                .fields
                .iter()
                .position(|f| f.name.eq_ignore_ascii_case(name))
        })
}

/// A value as `ToString()` writes it (`ReadAsString` on a primitive).
pub(super) fn net_text(value: &Val) -> String {
    match value {
        Val::Null => String::new(),
        Val::Str(s) | Val::Big(s) | Val::Date(_, s) => s.clone(),
        Val::Long(n) => n.to_string(),
        Val::Double(d) => double_to_string(*d),
        Val::Bool(true) => "True".into(),
        Val::Bool(false) => "False".into(),
    }
}

/// `MiscellaneousUtils.ToString`: null as `{null}`, text quoted.
fn net_display(value: &Val) -> String {
    match value {
        Val::Null => "{null}".into(),
        Val::Str(s) => format!("\"{s}\""),
        other => net_text(other),
    }
}
