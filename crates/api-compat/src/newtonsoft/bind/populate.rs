//! Objects filled property by property, or through their creator, and log levels.

use super::*;

impl Binder {
    /// `PopulateObject` (a class with a default constructor): each property read on its own,
    /// an error in one recorded and passed over.
    pub(super) fn populate_object(&mut self, class: &'static Class) -> R<Value> {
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
    pub(super) fn create_with_creator(&mut self, class: &'static Class) -> R<Value> {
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

    /// `StringEnumConverter.ReadJson` for a nullable enumeration.
    pub(super) fn read_choice(&mut self, names: &'static Names) -> R<Value> {
        let ty = Ty::Choice(names);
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
            (Token::String, Val::Str(s)) => parse_enum(names.values, s)
                .map(Value::from)
                .map_err(|()| fail(self)),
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
}
