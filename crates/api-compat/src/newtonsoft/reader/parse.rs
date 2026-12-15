//! `JsonTextReader`'s parsing of values, properties, comments and separators.

use super::*;

impl Reader {
    pub(super) fn process_value_comma(&mut self) -> R<()> {
        self.pos += 1;
        if self.state != State::PostValue {
            self.set(Token::Undefined)?;
            let error = self.unexpected(u16::from(b','));
            self.pos -= 1;
            return Err(error);
        }
        self.set_state_based_on_current();
        Ok(())
    }

    pub(super) fn parse_post_value(&mut self, ignore_comments: bool) -> R<bool> {
        loop {
            let c = self.ch(self.pos);
            match char::from_u32(u32::from(c)).unwrap_or('\u{fffd}') {
                '\0' => {
                    if self.at_end(self.pos) {
                        self.state = State::Finished;
                        return Ok(false);
                    }
                    self.pos += 1;
                }
                '}' => {
                    self.pos += 1;
                    self.set(Token::EndObject)?;
                    return Ok(true);
                }
                ']' => {
                    self.pos += 1;
                    self.set(Token::EndArray)?;
                    return Ok(true);
                }
                ')' => {
                    self.pos += 1;
                    self.set(Token::EndConstructor)?;
                    return Ok(true);
                }
                '/' => {
                    self.parse_comment(!ignore_comments)?;
                    if !ignore_comments {
                        return Ok(true);
                    }
                }
                ',' => {
                    self.pos += 1;
                    self.set_state_based_on_current();
                    return Ok(false);
                }
                ' ' | '\t' => self.pos += 1,
                '\r' => self.process_carriage_return(),
                '\n' => self.process_line_feed(),
                _ if is_white_space(c) => self.pos += 1,
                _ => {
                    return Err(self.reader_error(&format!(
                        "After parsing a value an unexpected character was encountered: {}.",
                        unit(c)
                    )));
                }
            }
        }
    }

    pub(super) fn parse_object(&mut self) -> R<bool> {
        loop {
            let c = self.ch(self.pos);
            match char::from_u32(u32::from(c)).unwrap_or('\u{fffd}') {
                '\0' => {
                    if self.at_end(self.pos) {
                        return Ok(false);
                    }
                    self.pos += 1;
                }
                '}' => {
                    self.set(Token::EndObject)?;
                    self.pos += 1;
                    return Ok(true);
                }
                '/' => {
                    self.parse_comment(true)?;
                    return Ok(true);
                }
                '\r' => self.process_carriage_return(),
                '\n' => self.process_line_feed(),
                ' ' | '\t' => self.pos += 1,
                _ if is_white_space(c) => self.pos += 1,
                _ => return self.parse_property(),
            }
        }
    }

    fn parse_property(&mut self) -> R<bool> {
        let first = self.ch(self.pos);
        if first == u16::from(b'"') || first == u16::from(b'\'') {
            self.pos += 1;
            self.read_string_into_buffer(first)?;
        } else if is_identifier(first) {
            self.parse_unquoted_property()?;
        } else {
            return Err(self.reader_error(&format!(
                "Invalid property identifier character: {}.",
                unit(first)
            )));
        }
        let name = String::from_utf16_lossy(&self.text);
        self.eat_whitespace();
        if self.ch(self.pos) != u16::from(b':') {
            return Err(self.reader_error(&format!(
                "Invalid character after parsing property name. Expected ':' but got: {}.",
                unit(self.ch(self.pos))
            )));
        }
        self.pos += 1;
        self.set_token(Token::PropertyName, Val::Str(name), true)?;
        Ok(true)
    }

    fn parse_unquoted_property(&mut self) -> R<()> {
        let start = self.pos;
        loop {
            let c = self.ch(self.pos);
            if c == 0 {
                if self.at_end(self.pos) {
                    return Err(
                        self.reader_error("Unexpected end while parsing unquoted property name.")
                    );
                }
                self.text = self.chars[start..self.pos].to_vec();
                return Ok(());
            }
            if is_identifier(c) {
                self.pos += 1;
                continue;
            }
            if is_white_space(c) || c == u16::from(b':') {
                self.text = self.chars[start..self.pos].to_vec();
                return Ok(());
            }
            return Err(self.reader_error(&format!(
                "Invalid JavaScript property identifier character: {}.",
                unit(c)
            )));
        }
    }

    pub(super) fn parse_value(&mut self) -> R<bool> {
        loop {
            let c = self.ch(self.pos);
            match char::from_u32(u32::from(c)).unwrap_or('\u{fffd}') {
                '\0' => {
                    if self.at_end(self.pos) {
                        return Ok(false);
                    }
                    self.pos += 1;
                }
                '"' | '\'' => {
                    self.parse_string(c, ReadType::Read)?;
                    return Ok(true);
                }
                't' => self.parse_literal(
                    "true",
                    Token::Boolean,
                    Val::Bool(true),
                    "Error parsing boolean value.",
                )?,
                'f' => self.parse_literal(
                    "false",
                    Token::Boolean,
                    Val::Bool(false),
                    "Error parsing boolean value.",
                )?,
                'n' => self.parse_value_n()?,
                'N' => self.parse_constant("NaN", ReadType::Read)?,
                'I' => self.parse_constant("Infinity", ReadType::Read)?,
                '-' => self.read_signed(ReadType::Read, '-')?,
                '/' => self.parse_comment(true)?,
                'u' => self.parse_literal(
                    "undefined",
                    Token::Undefined,
                    Val::Null,
                    "Error parsing undefined value.",
                )?,
                '{' => {
                    self.pos += 1;
                    self.set(Token::StartObject)?;
                }
                '[' => {
                    self.pos += 1;
                    self.set(Token::StartArray)?;
                }
                ']' => {
                    self.pos += 1;
                    self.set(Token::EndArray)?;
                }
                ',' => self.set(Token::Undefined)?,
                ')' => {
                    self.pos += 1;
                    self.set(Token::EndConstructor)?;
                }
                '\r' => {
                    self.process_carriage_return();
                    continue;
                }
                '\n' => {
                    self.process_line_feed();
                    continue;
                }
                ' ' | '\t' => {
                    self.pos += 1;
                    continue;
                }
                _ if is_white_space(c) => {
                    self.pos += 1;
                    continue;
                }
                _ if is_number(c) || c == u16::from(b'.') => self.parse_number(ReadType::Read)?,
                _ => return Err(self.unexpected(c)),
            }
            return Ok(true);
        }
    }

    /// `n`: `null`, or a `new X(…)` constructor.
    fn parse_value_n(&mut self) -> R<()> {
        if !self.ensure(1) {
            self.pos += 1;
            return Err(self.unexpected_end());
        }
        match self.ch(self.pos + 1) {
            next if next == u16::from(b'u') => {
                self.parse_literal("null", Token::Null, Val::Null, "Error parsing null value.")
            }
            next if next == u16::from(b'e') => self.parse_constructor(),
            _ => Err(self.unexpected(self.ch(self.pos))),
        }
    }

    /// `ParseConstructor`: `new`, the name (letters and digits), then `(`. The name is not
    /// kept: no answer of the Gateway shows it.
    fn parse_constructor(&mut self) -> R<()> {
        if !self.match_value_with_trailing_separator("new")? {
            return Err(self.reader_error("Unexpected content while parsing JSON."));
        }
        self.eat_whitespace();
        loop {
            let c = self.ch(self.pos);
            if c == 0 && self.at_end(self.pos) {
                return Err(self.reader_error("Unexpected end while parsing constructor."));
            }
            match c {
                13 => self.process_carriage_return(),
                10 => self.process_line_feed(),
                _ if c == u16::from(b'(') => break,
                _ if is_letter_or_digit(c) => {
                    self.pos += 1;
                    continue;
                }
                _ if c == 0 || is_white_space(c) => self.pos += 1,
                _ => return Err(self.not_a_constructor(c)),
            }
            break;
        }
        self.eat_whitespace();
        if self.ch(self.pos) != u16::from(b'(') {
            return Err(self.not_a_constructor(self.ch(self.pos)));
        }
        self.pos += 1;
        self.set(Token::StartConstructor)
    }

    fn not_a_constructor(&self, c: u16) -> Fail {
        self.reader_error(&format!(
            "Unexpected character while parsing constructor: {}.",
            unit(c)
        ))
    }

    pub(super) fn process_line_feed(&mut self) {
        self.pos += 1;
        self.line += 1;
        self.line_start = self.pos;
    }

    pub(super) fn process_carriage_return(&mut self) {
        self.pos += 1;
        let has_next = self.ensure(1);
        if has_next && self.ch(self.pos) == u16::from(b'\n') {
            self.pos += 1;
        }
        self.line += 1;
        self.line_start = self.pos;
    }

    pub(super) fn eat_whitespace(&mut self) {
        loop {
            let c = self.ch(self.pos);
            match c {
                0 if self.at_end(self.pos) => return,
                0 => self.pos += 1,
                13 => self.process_carriage_return(),
                10 => self.process_line_feed(),
                _ if is_white_space(c) => self.pos += 1,
                _ => return,
            }
        }
    }

    pub(super) fn parse_comment(&mut self, set_token: bool) -> R<()> {
        self.pos += 1;
        if !self.ensure(1) {
            return Err(self.reader_error("Unexpected end while parsing comment."));
        }
        let single = match self.ch(self.pos) {
            c if c == u16::from(b'*') => false,
            c if c == u16::from(b'/') => true,
            c => {
                return Err(self.reader_error(&format!(
                    "Error parsing comment. Expected: *, got {}.",
                    unit(c)
                )));
            }
        };
        self.pos += 1;
        let start = self.pos;
        loop {
            match self.ch(self.pos) {
                0 if self.at_end(self.pos) => {
                    if !single {
                        return Err(self.reader_error("Unexpected end while parsing comment."));
                    }
                    return self.end_comment(set_token, start, self.pos);
                }
                42 => {
                    self.pos += 1;
                    if !single && self.ensure(0) && self.ch(self.pos) == u16::from(b'/') {
                        self.end_comment(set_token, start, self.pos - 1)?;
                        self.pos += 1;
                        return Ok(());
                    }
                }
                13 if single => return self.end_comment(set_token, start, self.pos),
                10 if single => return self.end_comment(set_token, start, self.pos),
                13 => self.process_carriage_return(),
                10 => self.process_line_feed(),
                _ => self.pos += 1,
            }
        }
    }

    fn end_comment(&mut self, set_token: bool, start: usize, end: usize) -> R<()> {
        if set_token {
            let text = String::from_utf16_lossy(&self.chars[start..end]);
            self.set_token(Token::Comment, Val::Str(text), true)?;
        }
        Ok(())
    }

    /// `MatchValueWithTrailingSeparator`.
    pub(super) fn match_value_with_trailing_separator(&mut self, value: &str) -> R<bool> {
        if !self.ensure(value.len() - 1) {
            self.pos = self.chars.len();
            return Err(self.unexpected_end());
        }
        for (i, b) in value.bytes().enumerate() {
            if self.ch(self.pos + i) != u16::from(b) {
                self.pos += i;
                return Ok(false);
            }
        }
        self.pos += value.len();
        if !self.ensure(0) {
            return Ok(true);
        }
        Ok(self.is_separator(self.ch(self.pos)))
    }

    fn is_separator(&self, c: u16) -> bool {
        match char::from_u32(u32::from(c)).unwrap_or('\u{fffd}') {
            '}' | ']' | ',' | ' ' | '\t' | '\n' | '\r' | '\0' => true,
            '/' => self.ensure(1) && matches!(self.ch(self.pos + 1), 42 | 47),
            ')' => matches!(self.state, State::Constructor | State::ConstructorStart),
            _ => is_white_space(c),
        }
    }

    pub(super) fn parse_literal(
        &mut self,
        text: &str,
        token: Token,
        value: Val,
        error: &str,
    ) -> R<()> {
        if self.match_value_with_trailing_separator(text)? {
            self.set_token(token, value, true)
        } else {
            Err(self.reader_error(error))
        }
    }

    /// `NaN`, `Infinity` and `-Infinity`.
    pub(super) fn parse_constant(&mut self, text: &str, kind: ReadType) -> R<()> {
        if !self.match_value_with_trailing_separator(text)? {
            return Err(self.reader_error(&format!("Error parsing {text} value.")));
        }
        match kind {
            ReadType::Read => {
                let v = match text {
                    "NaN" => f64::NAN,
                    "Infinity" => f64::INFINITY,
                    _ => f64::NEG_INFINITY,
                };
                self.set_token(Token::Float, Val::Double(v), true)
            }
            ReadType::String => self.set_token(Token::String, Val::Str(text.into()), true),
            _ => Err(self.reader_error(&format!("Cannot read {text} value."))),
        }
    }
}
