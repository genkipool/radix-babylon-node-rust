//! Values, objects and lists built from the tokens, as `CreateValueInternal` does.

use super::*;

impl Binder {
    /// `CreateValueInternal`.
    pub(super) fn create_value(&mut self, ty: Ty) -> R<Value> {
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
            (Ty::Int32 | Ty::Int | Ty::Int64 | Ty::Long, Val::Long(n)) => Some(Value::from(*n)),
            (Ty::Int64 | Ty::Long, Val::Double(d)) => double_to_int64(*d).map(Value::from),
            (Ty::Int64 | Ty::Long, Val::Bool(b)) => Some(Value::from(i64::from(*b))),
            (Ty::Int64 | Ty::Long, Val::Str(s)) => parse_integer(s).flatten().map(Value::from),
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
}
