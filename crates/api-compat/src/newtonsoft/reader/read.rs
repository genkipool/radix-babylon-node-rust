//! The reader's token state and its `Read`/`ReadAs*` entry points.

use super::*;

impl Reader {
    pub(in crate::newtonsoft) fn set_token(
        &mut self,
        token: Token,
        value: Val,
        update_index: bool,
    ) -> R<()> {
        self.token = token;
        self.value = value;
        match token {
            Token::StartObject => {
                self.state = State::ObjectStart;
                self.push(Container::Object)?;
            }
            Token::StartArray => {
                self.state = State::ArrayStart;
                self.push(Container::Array)?;
            }
            Token::EndObject => self.validate_end(Container::Object, token)?,
            Token::EndArray => self.validate_end(Container::Array, token)?,
            Token::EndConstructor => self.validate_end(Container::Constructor, token)?,
            Token::PropertyName => {
                self.state = State::Property;
                if let Val::Str(name) = &self.value {
                    self.current.property = Some(name.clone());
                }
            }
            Token::Comment | Token::None => {}
            _ => self.set_post_value_state(update_index),
        }
        Ok(())
    }

    pub(super) fn set(&mut self, token: Token) -> R<()> {
        self.set_token(token, Val::Null, true)
    }

    pub(super) fn set_post_value_state(&mut self, update_index: bool) {
        self.state = if self.current.kind == Container::None {
            State::Finished
        } else {
            State::PostValue
        };
        if update_index {
            self.update_scope();
        }
    }

    pub(super) fn update_scope(&mut self) {
        if self.current.has_index() {
            self.current.position += 1;
        }
    }

    fn validate_end(&mut self, expected: Container, token: Token) -> R<()> {
        let closed = self.pop();
        if closed != expected {
            return Err(self.reader_error(&format!(
                "JsonToken {token} is not valid for closing JsonType {closed:?}."
            )));
        }
        self.state = if self.current.kind == Container::None {
            State::Finished
        } else {
            State::PostValue
        };
        Ok(())
    }

    pub(super) fn set_state_based_on_current(&mut self) {
        self.state = match self.current.kind {
            Container::Object => State::Object,
            Container::Array => State::Array,
            Container::Constructor => State::Constructor,
            Container::None => State::Finished,
        };
    }

    /// `Skip`: past the current token's value, or its whole object or array.
    pub(in crate::newtonsoft) fn skip(&mut self) -> R<()> {
        if self.token == Token::PropertyName {
            self.read()?;
        }
        if self.token.is_start() {
            let depth = self.depth();
            while self.read()? && depth < self.depth() {}
        }
        Ok(())
    }

    /// `ReadAndMoveToContent`.
    pub(in crate::newtonsoft) fn read_to_content(&mut self) -> R<bool> {
        if !self.read()? {
            return Ok(false);
        }
        while matches!(self.token, Token::None | Token::Comment) {
            if !self.read()? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    // --- JsonTextReader -----------------------------------------------------------------

    pub(in crate::newtonsoft) fn read(&mut self) -> R<bool> {
        if self.replay.is_some() {
            return self.replay_read();
        }
        loop {
            match self.state {
                State::Start
                | State::Property
                | State::Array
                | State::ArrayStart
                | State::Constructor => return self.parse_value(),
                State::Object | State::ObjectStart => return self.parse_object(),
                State::PostValue => {
                    if self.parse_post_value(false)? {
                        return Ok(true);
                    }
                }
                State::Finished => {
                    if self.ensure(0) {
                        self.eat_whitespace();
                        if self.at_end(self.pos) {
                            self.set(Token::None)?;
                            return Ok(false);
                        }
                        if self.ch(self.pos) == u16::from(b'/') {
                            self.parse_comment(true)?;
                            return Ok(true);
                        }
                        return Err(self.reader_error(&format!(
                            "Additional text encountered after finished reading JSON content: {}.",
                            unit(self.ch(self.pos))
                        )));
                    }
                    self.set(Token::None)?;
                    return Ok(false);
                }
            }
        }
    }

    /// `ReadAsString`, `ReadAsInt32`, `ReadAsBoolean` or `ReadAsDateTime`: the next value read
    /// as that type, or an error.
    pub(in crate::newtonsoft) fn read_as(&mut self, kind: ReadType) -> R<()> {
        if self.replay.is_some() {
            return self.replay_read_as(kind);
        }
        match self.state {
            State::PostValue => {
                if self.parse_post_value(true)? {
                    return Ok(());
                }
                self.read_as_value(kind)
            }
            State::Finished => self.read_finished(),
            State::Object | State::ObjectStart => {
                Err(self.reader_error(&format!("Unexpected state: {:?}.", self.state)))
            }
            _ => self.read_as_value(kind),
        }
    }

    fn read_as_value(&mut self, kind: ReadType) -> R<()> {
        loop {
            let c = self.ch(self.pos);
            if let Some(done) = self.read_as_specific(kind, c)? {
                return Ok(done);
            }
            match char::from_u32(u32::from(c)).unwrap_or('\u{fffd}') {
                '\0' => {
                    if self.at_end(self.pos) {
                        return self.set_token(Token::None, Val::Null, false);
                    }
                    self.pos += 1;
                }
                'n' => return self.handle_null(),
                '/' => self.parse_comment(false)?,
                ',' => self.process_value_comma()?,
                ']' => {
                    self.pos += 1;
                    if matches!(
                        self.state,
                        State::Array | State::ArrayStart | State::PostValue
                    ) {
                        return self.set(Token::EndArray);
                    }
                    return Err(self.unexpected(c));
                }
                '\r' => self.process_carriage_return(),
                '\n' => self.process_line_feed(),
                ' ' | '\t' => self.pos += 1,
                _ => {
                    self.pos += 1;
                    if !is_white_space(c) {
                        return Err(self.unexpected(c));
                    }
                }
            }
        }
    }

    /// The characters each `ReadAs…` reads its own way: `Some(())` once read.
    fn read_as_specific(&mut self, kind: ReadType, c: u16) -> R<Option<()>> {
        let Some(ch) = char::from_u32(u32::from(c)) else {
            return Ok(None);
        };
        let quoted = ch == '"' || ch == '\'';
        let number = ch == '.' || ch.is_ascii_digit();
        match kind {
            ReadType::String | ReadType::DateTime => {
                if quoted {
                    self.parse_string(c, kind)?;
                    return self.finish_quoted_string(kind).map(Some);
                }
                if ch == '-' || ch == 'I' || ch == 'N' {
                    return self.read_signed(kind, ch).map(Some);
                }
                if number || ch == 't' || ch == 'f' {
                    if kind != ReadType::String {
                        self.pos += 1;
                        return Err(self.unexpected(c));
                    }
                    if number {
                        self.parse_number(ReadType::String)?;
                    } else {
                        let expected = if ch == 't' { "true" } else { "false" };
                        if !self.match_value_with_trailing_separator(expected)? {
                            return Err(self.unexpected(self.ch(self.pos)));
                        }
                        self.set_token(Token::String, Val::Str(expected.into()), true)?;
                    }
                    return Ok(Some(()));
                }
            }
            ReadType::Int32 => {
                if quoted {
                    self.parse_string(c, kind)?;
                    return self.finish_quoted_int32().map(Some);
                }
                if ch == '-' || ch == 'I' || ch == 'N' {
                    return self.read_signed(kind, ch).map(Some);
                }
                if number {
                    self.parse_number(kind)?;
                    return Ok(Some(()));
                }
            }
            ReadType::Boolean => return self.read_boolean_specific(c, ch, quoted),
            ReadType::Read => {}
        }
        Ok(None)
    }

    fn read_boolean_specific(&mut self, c: u16, ch: char, quoted: bool) -> R<Option<()>> {
        if quoted {
            self.parse_string(c, ReadType::Read)?;
            let s = String::from_utf16_lossy(&self.text);
            return self.read_boolean_string(&s).map(Some);
        }
        if ch == '-' || ch == '.' || ch.is_ascii_digit() {
            self.parse_number(ReadType::Read)?;
            let b = match &self.value {
                Val::Big(_) => true,
                Val::Long(n) => *n != 0,
                Val::Double(d) => *d != 0.0,
                _ => false,
            };
            self.set_token(Token::Boolean, Val::Bool(b), false)?;
            return Ok(Some(()));
        }
        if ch == 't' || ch == 'f' {
            let expected = if ch == 't' { "true" } else { "false" };
            if !self.match_value_with_trailing_separator(expected)? {
                return Err(self.unexpected(self.ch(self.pos)));
            }
            self.set_token(Token::Boolean, Val::Bool(ch == 't'), true)?;
            return Ok(Some(()));
        }
        Ok(None)
    }

    /// `-` (a number or `-Infinity`), `Infinity` and `NaN` as a `ReadAs…` reads them.
    pub(super) fn read_signed(&mut self, kind: ReadType, ch: char) -> R<()> {
        match ch {
            '-' if self.ensure(1) && self.ch(self.pos + 1) == u16::from(b'I') => {
                self.parse_constant("-Infinity", kind)
            }
            '-' => self.parse_number(kind),
            'I' => self.parse_constant("Infinity", kind),
            _ => self.parse_constant("NaN", kind),
        }
    }

    pub(super) fn read_boolean_string(&mut self, s: &str) -> R<()> {
        if s.is_empty() {
            return self.set_token(Token::Null, Val::Null, false);
        }
        if let Some(b) = parse_bool(s) {
            return self.set_token(Token::Boolean, Val::Bool(b), false);
        }
        self.set_token(Token::String, Val::Str(s.into()), false)?;
        Err(self.reader_error(&format!("Could not convert string to boolean: {s}.")))
    }

    fn finish_quoted_string(&mut self, kind: ReadType) -> R<()> {
        if kind != ReadType::DateTime {
            return Ok(());
        }
        let s = match &self.value {
            Val::Str(s) => s.clone(),
            _ => return Ok(()),
        };
        if s.is_empty() {
            return self.set_token(Token::Null, Val::Null, false);
        }
        match parse_date_time(&s) {
            Some(ms) => self.set_token(Token::Date, Val::Date(ms, s), false),
            None => Err(self.reader_error(&format!("Could not convert string to DateTime: {s}."))),
        }
    }

    fn finish_quoted_int32(&mut self) -> R<()> {
        let s = String::from_utf16_lossy(&self.text);
        if s.is_empty() {
            return self.set_token(Token::Null, Val::Null, false);
        }
        match super::super::dotnet::parse_integer(&s) {
            Some(Some(n)) if i32::try_from(n).is_ok() => {
                self.set_token(Token::Integer, Val::Long(n), false)
            }
            _ => {
                self.set_token(Token::String, Val::Str(s.clone()), false)?;
                Err(self.reader_error(&format!("Could not convert string to integer: {s}.")))
            }
        }
    }

    fn handle_null(&mut self) -> R<()> {
        if self.ensure(1) {
            if self.ch(self.pos + 1) == u16::from(b'u') {
                return self.parse_literal(
                    "null",
                    Token::Null,
                    Val::Null,
                    "Error parsing null value.",
                );
            }
            self.pos += 2;
            return Err(self.unexpected(self.ch(self.pos - 1)));
        }
        self.pos = self.chars.len();
        Err(self.unexpected_end())
    }

    fn read_finished(&mut self) -> R<()> {
        if self.ensure(0) {
            self.eat_whitespace();
            if self.at_end(self.pos) {
                return Ok(());
            }
            if self.ch(self.pos) == u16::from(b'/') {
                self.parse_comment(false)?;
            } else {
                return Err(self.reader_error(&format!(
                    "Additional text encountered after finished reading JSON content: {}.",
                    unit(self.ch(self.pos))
                )));
            }
        }
        self.set(Token::None)
    }
}
