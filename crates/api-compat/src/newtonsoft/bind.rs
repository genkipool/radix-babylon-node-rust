//! `JsonSerializerInternalReader` for the Gateway's request types, and how
//! `NewtonsoftJsonInputFormatter` files each error it raises in the ModelState.

use super::dotnet::{double_to_int64, double_to_string, parse_integer, parse_level};
use super::reader::{Fail, R, ReadType, Reader, Token, Val};
use serde_json::{Map, Number, Value};

/// A property's .NET type, as far as reading it goes.
#[derive(Debug, Clone, Copy)]
pub enum Ty {
    /// `string`.
    Str,
    /// `int?`.
    Int32,
    /// `long?`.
    Int64,
    /// `bool` (not nullable).
    Bool,
    /// `DateTime?` (the value kept as its text).
    Date,
    /// `ResourceAggregationLevel?`, read by a `StringEnumConverter` (the value kept as its
    /// number).
    Level,
    /// `List<T>`.
    List(&'static Ty),
    /// A model class.
    Obj(&'static Class),
    /// `ProgrammaticScryptoSborValue`, read by `JsonSubtypes` on `kind` (kept as JSON).
    Sbor,
}

/// A model class of the Gateway's SDK.
#[derive(Debug)]
pub struct Class {
    /// Its name in `RadixDlt.NetworkGateway.GatewayApiSdk.Model`.
    pub name: &'static str,
    /// Built by a constructor with parameters (no `[JsonConstructor]` default one): its
    /// properties are read before it is built, and an error in one ends the whole object.
    pub creator: bool,
    pub fields: &'static [Field],
}

/// A property: its JSON name, type, and whether it is `[DataMember(IsRequired = true)]`.
#[derive(Debug)]
pub struct Field {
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
            Self::Bool => "System.Boolean".into(),
            Self::Date => "System.Nullable`1[System.DateTime]".into(),
            Self::Level => format!("System.Nullable`1[{MODEL}ResourceAggregationLevel]"),
            Self::List(item) => format!("System.Collections.Generic.List`1[{}]", item.type_name()),
            Self::Obj(class) => format!("{MODEL}{}", class.name),
            Self::Sbor => format!("{MODEL}ProgrammaticScryptoSborValue"),
        }
    }

    /// `GetExpectedDescription`.
    fn expected(self) -> &'static str {
        match self {
            Self::Obj(_) | Self::Sbor => "JSON object (e.g. {\"name\":\"value\"})",
            Self::List(_) => "JSON array (e.g. [1,2,3])",
            _ => "JSON primitive value (e.g. string, number, boolean, null)",
        }
    }

    fn nullable(self) -> bool {
        !matches!(self, Self::Bool)
    }

    fn has_converter(self) -> bool {
        matches!(self, Self::Level | Self::Sbor)
    }
}

/// The body read into `class`: the model as JSON (canonical property names, converted values,
/// nulls and unknown properties left out), or the ModelState errors (key, message) in the order
/// raised.
///
/// # Errors
/// Every error Newtonsoft raises reading the body, or "A non-empty request body is required."
/// when it holds no model.
pub fn bind(body: &[u8], class: &'static Class) -> Result<Value, Vec<(String, String)>> {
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
    /// with it.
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
        self.errors.push((path, fail.message));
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
            Ty::Int32 => ReadType::Int32,
            Ty::Bool => ReadType::Boolean,
            Ty::Date => ReadType::DateTime,
            Ty::Int64 => {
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
            Ty::Level => self.read_level(),
            Ty::Sbor => self.read_sbor(),
            _ => self.create_value(ty),
        }
    }

    /// `CreateValueInternal`.
    fn create_value(&mut self, ty: Ty) -> R<Value> {
        loop {
            match self.reader.token {
                Token::StartObject => return self.create_object(ty),
                Token::StartArray => return self.create_list(ty),
                Token::String => {
                    let s = match &self.reader.value {
                        Val::Str(s) => s.clone(),
                        _ => String::new(),
                    };
                    // `CoerceEmptyStringToNull`.
                    if s.is_empty() && !matches!(ty, Ty::Str) && ty.nullable() {
                        return Ok(Value::Null);
                    }
                    return self.ensure_type(&Val::Str(s), ty);
                }
                Token::Integer
                | Token::Float
                | Token::Boolean
                | Token::Date
                | Token::Null
                | Token::Undefined => {
                    let value = self.reader.value.clone();
                    return self.ensure_type(&value, ty);
                }
                Token::Comment => {}
                other => {
                    return Err(self.reader.serialization_error(&format!(
                        "Unexpected token while deserializing object: {other}"
                    )));
                }
            }
            if !self.reader.read()? {
                return Err(self
                    .reader
                    .serialization_error("Unexpected end when deserializing object."));
            }
        }
    }

    /// `EnsureType`: a token's value as `ty`.
    fn ensure_type(&mut self, value: &Val, ty: Ty) -> R<Value> {
        let converted = match (ty, value) {
            (_, Val::Null) if ty.nullable() => Some(Value::Null),
            (Ty::Str, Val::Str(s)) => Some(Value::String(s.clone())),
            (Ty::Str, other) => Some(Value::String(net_text(other))),
            (Ty::Int32 | Ty::Int64, Val::Long(n)) => Some(Value::from(*n)),
            (Ty::Int64, Val::Double(d)) => double_to_int64(*d).map(Value::from),
            (Ty::Int64, Val::Bool(b)) => Some(Value::from(i64::from(*b))),
            (Ty::Int64, Val::Str(s)) => parse_integer(s).flatten().map(Value::from),
            (Ty::Bool, Val::Bool(b)) => Some(Value::Bool(*b)),
            (Ty::Date, Val::Date(_, text)) => Some(Value::String(text.clone())),
            _ => None,
        };
        converted.ok_or_else(|| {
            self.reader.serialization_error(&format!(
                "Error converting value {} to type '{}'.",
                net_display(value),
                ty.type_name()
            ))
        })
    }

    /// `CreateObject` (after its `{`).
    fn create_object(&mut self, ty: Ty) -> R<Value> {
        if !self.reader.read()? {
            return Err(self
                .reader
                .serialization_error("Unexpected end when reading JSON."));
        }
        match ty {
            Ty::Obj(class) if class.creator => self.create_with_creator(class),
            Ty::Obj(class) => self.populate_object(class),
            _ => Err(self.reader.serialization_error(&format!(
                "Cannot deserialize the current JSON object (e.g. {{\"name\":\"value\"}}) into type \
                 '{0}' because the type requires a {1} to deserialize correctly.\nTo fix this error \
                 either change the JSON to a {1} or change the deserialized type so that it is a \
                 normal .NET type (e.g. not a primitive type like integer, not a collection type \
                 like an array or List<T>) that can be deserialized from a JSON object. \
                 JsonObjectAttribute can also be added to the type to force it to deserialize from \
                 a JSON object.\n",
                ty.type_name(),
                ty.expected()
            ))),
        }
    }

    /// `CreateList` and `PopulateList`.
    fn create_list(&mut self, ty: Ty) -> R<Value> {
        let Ty::List(item) = ty else {
            return Err(self.reader.serialization_error(&format!(
                "Cannot deserialize the current JSON array (e.g. [1,2,3]) into type '{0}' because \
                 the type requires a {1} to deserialize correctly.\nTo fix this error either change \
                 the JSON to a {1} or change the deserialized type to an array or a type that \
                 implements a collection interface (e.g. ICollection, IList) like List<T> that can \
                 be deserialized from a JSON array. JsonArrayAttribute can also be added to the \
                 type to force it to deserialize from a JSON array.\n",
                ty.type_name(),
                ty.expected()
            )));
        };
        let depth = self.reader.depth();
        let mut items = Vec::new();
        let mut previous_error = None;
        let mut finished = false;
        loop {
            let step = self.read_for_type(*item).and_then(|any| {
                if !any {
                    return Ok(false);
                }
                match self.reader.token {
                    Token::EndArray => finished = true,
                    Token::Comment => {}
                    _ => items.push(self.read_value(*item)?),
                }
                Ok(true)
            });
            match step {
                Ok(true) if !finished => {}
                Ok(_) => break,
                Err(fail) if fail.abort => return Err(fail),
                Err(fail) => {
                    let at = self.reader.position_at(depth);
                    self.record(None, fail);
                    // The Gateway lists an error met while skipping past an item's once, and
                    // reads no further (recorded against the Gateway, e.g. `[{}]` as strings).
                    if let Err(mut fail) = self.handle_error(true, depth + 1) {
                        self.record(None, fail.clone());
                        fail.abort = true;
                        return Err(fail);
                    }
                    if previous_error == Some(at) {
                        return Err(self
                            .reader
                            .serialization_error("Infinite loop detected from error handling."));
                    }
                    previous_error = Some(at);
                }
            }
        }
        if !finished {
            self.unexpected_end("Unexpected end when deserializing array.");
        }
        Ok(Value::Array(items))
    }

    /// `PopulateObject` (a class with a default constructor): each property read on its own,
    /// an error in one recorded and passed over.
    fn populate_object(&mut self, class: &'static Class) -> R<Value> {
        let mut model = Map::new();
        let mut present = vec![false; class.fields.len()];
        let depth = self.reader.depth();
        let mut finished = false;
        loop {
            match self.reader.token {
                Token::PropertyName => {
                    let name = self.reader.text_of_property();
                    if let Err(fail) =
                        self.populate_property(class, &name, &mut model, &mut present)
                    {
                        if fail.abort {
                            return Err(fail);
                        }
                        self.record(Some(&name), fail);
                        self.handle_error(true, depth)?;
                    }
                }
                Token::EndObject => finished = true,
                Token::Comment => {}
                other => {
                    return Err(self.reader.serialization_error(&format!(
                        "Unexpected token when deserializing object: {other}"
                    )));
                }
            }
            if finished || !self.reader.read()? {
                break;
            }
        }
        if !finished {
            self.unexpected_end("Unexpected end when deserializing object.");
        }
        for (field, present) in class.fields.iter().zip(present) {
            if field.required && !present {
                let fail = self.reader.serialization_error(&format!(
                    "Required property '{}' not found in JSON.",
                    field.name
                ));
                self.record(Some(field.name), fail);
                self.handle_error(true, depth)?;
            }
        }
        Ok(Value::Object(model))
    }

    fn populate_property(
        &mut self,
        class: &'static Class,
        name: &str,
        model: &mut Map<String, Value>,
        present: &mut [bool],
    ) -> R<()> {
        let Some(at) = closest(class, name) else {
            if self.reader.read()? {
                self.reader.skip()?;
            }
            return Ok(());
        };
        let field = &class.fields[at];
        if !self.read_for_type(field.ty)? {
            return Err(self
                .reader
                .serialization_error(&format!("Unexpected end when setting {name}'s value.")));
        }
        present[at] = true;
        // `NullValueHandling.Ignore`: a null leaves the property as it was.
        if self.reader.token == Token::Null {
            return Ok(());
        }
        let value = self.read_value(field.ty)?;
        model.insert(field.name.to_owned(), value);
        Ok(())
    }

    /// `CreateObjectUsingCreatorWithParameters`: every property read first, any error passed
    /// up to the enclosing object.
    fn create_with_creator(&mut self, class: &'static Class) -> R<Value> {
        let mut model = Map::new();
        let mut exit = false;
        loop {
            match self.reader.token {
                Token::PropertyName => {
                    let name = self.reader.text_of_property();
                    match closest(class, &name) {
                        Some(at) => {
                            let field = &class.fields[at];
                            if !self.read_for_type(field.ty)? {
                                return Err(self.reader.serialization_error(&format!(
                                    "Unexpected end when setting {name}'s value."
                                )));
                            }
                            let value = self.read_value(field.ty)?;
                            model.insert(field.name.to_owned(), value);
                        }
                        None => {
                            if !self.reader.read()? {
                                return Err(self.reader.serialization_error(&format!(
                                    "Unexpected end when setting {name}'s value."
                                )));
                            }
                            self.reader.skip()?;
                        }
                    }
                }
                Token::Comment => {}
                Token::EndObject => exit = true,
                other => {
                    return Err(self.reader.serialization_error(&format!(
                        "Unexpected token when deserializing object: {other}"
                    )));
                }
            }
            if exit || !self.reader.read()? {
                break;
            }
        }
        if !exit {
            self.unexpected_end("Unexpected end when deserializing object.");
        }
        model.retain(|_, v| !v.is_null());
        Ok(Value::Object(model))
    }

    /// `StringEnumConverter.ReadJson` for `ResourceAggregationLevel?`.
    fn read_level(&mut self) -> R<Value> {
        let ty = Ty::Level;
        let fail = |binder: &Self| {
            binder.reader.serialization_error(&format!(
                "Error converting value {} to type '{}'.",
                net_display(&binder.reader.value),
                ty.type_name()
            ))
        };
        match (&self.reader.token, &self.reader.value) {
            (Token::Null, _) => Ok(Value::Null),
            (Token::String, Val::Str(s)) if s.is_empty() => Ok(Value::Null),
            (Token::String, Val::Str(s)) => {
                parse_level(s).map(Value::from).map_err(|()| fail(self))
            }
            (Token::Integer, Val::Long(n)) => {
                // `Enum.ToObject` keeps the low 32 bits.
                let low = *n as i32;
                Ok(Value::from(i64::from(low)))
            }
            (Token::Integer, _) => Err(fail(self)),
            (token, _) => Err(self
                .reader
                .serialization_error(&format!("Unexpected token {token} when parsing enum."))),
        }
    }

    /// `JsonSubtypes` on `kind`: null, or an object kept whole once it names its kind.
    fn read_sbor(&mut self) -> R<Value> {
        match self.reader.token {
            Token::Null => Ok(Value::Null),
            Token::StartObject => {
                let (line, position) = (self.reader.line_number(), self.reader.line_position());
                let object = self.load()?;
                if object.get("kind").is_some() {
                    return Ok(object);
                }
                // Read again as the base type, from the object alone: its required `kind` is
                // missing; that read's error is recorded and the value left null.
                let message = super::reader::format_message(
                    "",
                    line,
                    position,
                    "Required property 'kind' not found in JSON.",
                );
                self.errors.push(("kind".into(), message));
                Ok(Value::Null)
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

    /// `JToken.ReadFrom`: the value at the reader, whole.
    fn load(&mut self) -> R<Value> {
        match self.reader.token {
            Token::StartObject => {
                let mut map = Map::new();
                loop {
                    if !self.reader.read()? {
                        return Err(self
                            .reader
                            .reader_error("Unexpected end of content while loading JObject."));
                    }
                    match self.reader.token {
                        Token::EndObject => return Ok(Value::Object(map)),
                        Token::PropertyName => {
                            let name = self.reader.text_of_property();
                            if !self.reader.read()? {
                                return Err(self.reader.reader_error(
                                    "Unexpected end of content while loading JObject.",
                                ));
                            }
                            let value = self.load()?;
                            map.insert(name, value);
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
                        Token::EndArray => return Ok(Value::Array(items)),
                        Token::Comment => {}
                        _ => items.push(self.load()?),
                    }
                }
            }
            _ => Ok(match &self.reader.value {
                Val::Null => Value::Null,
                Val::Str(s) | Val::Big(s) | Val::Date(_, s) => Value::String(s.clone()),
                Val::Long(n) => Value::from(*n),
                Val::Double(d) => Number::from_f64(*d).map_or(Value::Null, Value::Number),
                Val::Bool(b) => Value::Bool(*b),
            }),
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
fn net_text(value: &Val) -> String {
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
