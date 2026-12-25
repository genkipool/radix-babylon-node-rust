//! `JsonTextReader`'s strings, escapes and numbers.

use super::*;

impl Reader {
    pub(super) fn parse_string(&mut self, quote: u16, kind: ReadType) -> R<()> {
        self.pos += 1;
        self.read_string_into_buffer(quote)?;
        self.set_post_value_state(true);
        match kind {
            ReadType::Int32 | ReadType::Boolean => Ok(()),
            _ => {
                let text = String::from_utf16_lossy(&self.text);
                self.set_token(Token::String, Val::Str(text), false)
            }
        }
    }

    pub(super) fn read_string_into_buffer(&mut self, quote: u16) -> R<()> {
        let mut out: Vec<u16> = Vec::new();
        loop {
            let c = self.ch(self.pos);
            self.pos += 1;
            match c {
                0 if self.at_end(self.pos - 1) => {
                    self.pos -= 1;
                    return Err(self.reader_error(&format!(
                        "Unterminated string. Expected delimiter: {}.",
                        unit(quote)
                    )));
                }
                92 => out.extend(self.read_escape(quote)?),
                13 => {
                    let from = self.pos - 1;
                    self.pos = from;
                    self.process_carriage_return();
                    out.extend_from_slice(&self.chars[from..self.pos]);
                }
                10 => {
                    self.pos -= 1;
                    self.process_line_feed();
                    out.push(10);
                }
                _ if c == quote => {
                    self.text = out;
                    return Ok(());
                }
                _ => out.push(c),
            }
        }
    }

    /// After a `\`: the units it stands for.
    fn read_escape(&mut self, quote: u16) -> R<Vec<u16>> {
        if !self.ensure(0) {
            return Err(self.reader_error(&format!(
                "Unterminated string. Expected delimiter: {}.",
                unit(quote)
            )));
        }
        let c = self.ch(self.pos);
        self.pos += 1;
        let one = match char::from_u32(u32::from(c)).unwrap_or('\u{fffd}') {
            'b' => 8,
            't' => 9,
            'n' => 10,
            'f' => 12,
            'r' => 13,
            '\\' | '"' | '\'' | '/' => c,
            'u' => return self.read_unicode_escape(),
            _ => {
                return Err(self.reader_error(&format!("Bad JSON escape sequence: \\{}.", unit(c))));
            }
        };
        Ok(vec![one])
    }

    fn read_unicode_escape(&mut self) -> R<Vec<u16>> {
        let first = self.parse_unicode()?;
        if (0xDC00..=0xDFFF).contains(&first) {
            return Ok(vec![0xFFFD]);
        }
        if !(0xD800..=0xDBFF).contains(&first) {
            return Ok(vec![first]);
        }
        let mut out = Vec::new();
        let mut high = first;
        loop {
            if self.ensure(2)
                && self.ch(self.pos) == u16::from(b'\\')
                && self.ch(self.pos + 1) == u16::from(b'u')
            {
                self.pos += 2;
                let next = self.parse_unicode()?;
                if (0xDC00..=0xDFFF).contains(&next) {
                    out.extend([high, next]);
                    return Ok(out);
                }
                out.push(0xFFFD);
                if (0xD800..=0xDBFF).contains(&next) {
                    high = next;
                    continue;
                }
                out.push(next);
                return Ok(out);
            }
            out.push(0xFFFD);
            return Ok(out);
        }
    }

    fn parse_unicode(&mut self) -> R<u16> {
        if !self.ensure(4) {
            return Err(self.reader_error("Unexpected end while parsing Unicode escape sequence."));
        }
        let hex = String::from_utf16_lossy(&self.chars[self.pos..self.pos + 4]);
        match u16::from_str_radix(&hex, 16) {
            Ok(v) if hex.bytes().all(|b| b.is_ascii_hexdigit()) => {
                self.pos += 4;
                Ok(v)
            }
            _ => Err(self.reader_error(&format!("Invalid Unicode escape sequence: \\u{hex}."))),
        }
    }

    pub(super) fn parse_number(&mut self, kind: ReadType) -> R<()> {
        let start = self.pos;
        let first = self.ch(start);
        let mut at = start;
        loop {
            let c = self.ch(at);
            // `ReadNumberIntoBuffer`: a NUL ends the number, at the end of the text or inside it.
            if c == 0 {
                self.pos = at;
                break;
            }
            let b = u8::try_from(c).unwrap_or(0);
            if matches!(b, b'-' | b'+' | b'a'..=b'f' | b'A'..=b'F' | b'x' | b'X' | b'.' | b'0'..=b'9')
            {
                at += 1;
                continue;
            }
            self.pos = at;
            if is_white_space(c) || matches!(b, b',' | b'}' | b']' | b')' | b'/') {
                break;
            }
            return Err(self.reader_error(&format!(
                "Unexpected character encountered while parsing number: {}.",
                unit(c)
            )));
        }
        self.set_post_value_state(true);
        let text = String::from_utf16_lossy(&self.chars[start..self.pos]);
        let (token, value) = self.number_value(kind, first, &text)?;
        self.set_token(token, value, false)
    }

    /// `ParseReadNumber`: the number's token and value as `kind` reads it.
    fn number_value(&mut self, kind: ReadType, first: u16, text: &str) -> R<(Token, Val)> {
        let single_digit = text.len() == 1 && (48..=57).contains(&first);
        let second = text.as_bytes().get(1).copied();
        let non_base10 = first == u16::from(b'0')
            && text.len() > 1
            && !matches!(second, Some(b'.' | b'e' | b'E'));
        match kind {
            ReadType::String => {
                let ok = if non_base10 {
                    parse_radix(text).is_some()
                } else {
                    parse_double(text).is_some()
                };
                if !ok {
                    return Err(
                        self.throw(&format!("Input string '{text}' is not a valid number."))
                    );
                }
                Ok((Token::String, Val::Str(text.into())))
            }
            ReadType::Int32 => {
                let parsed = if single_digit {
                    Parsed::Ok(i64::from(first - u16::from(b'0')))
                } else if non_base10 {
                    // .NET reads the digits as the bits of an unsigned 32-bit number.
                    match parse_radix(text).and_then(|v| u32::try_from(v).ok()) {
                        Some(v) => Parsed::Ok(i64::from(i32::from_ne_bytes(v.to_ne_bytes()))),
                        None => Parsed::Invalid,
                    }
                } else {
                    int_try_parse(text, 10, i128::from(i32::MIN), i128::from(i32::MAX))
                };
                match parsed {
                    Parsed::Ok(v) => Ok((Token::Integer, Val::Long(v))),
                    Parsed::Overflow => Err(self.throw(&format!(
                        "JSON integer {text} is too large or small for an Int32."
                    ))),
                    Parsed::Invalid => {
                        Err(self.throw(&format!("Input string '{text}' is not a valid integer.")))
                    }
                }
            }
            ReadType::DateTime => Err(self.reader_error("Cannot read number value as type.")),
            _ => self.number_read(first, text, single_digit, non_base10),
        }
    }

    fn number_read(
        &mut self,
        first: u16,
        text: &str,
        single: bool,
        non_base10: bool,
    ) -> R<(Token, Val)> {
        if single {
            return Ok((
                Token::Integer,
                Val::Long(i64::from(first - u16::from(b'0'))),
            ));
        }
        if non_base10 {
            return match parse_radix(text) {
                Some(v) => Ok((
                    Token::Integer,
                    Val::Long(i64::from_ne_bytes(v.to_ne_bytes())),
                )),
                None => Err(self.throw(&format!("Input string '{text}' is not a valid number."))),
            };
        }
        match int_try_parse(text, 19, i128::from(i64::MIN), i128::from(i64::MAX)) {
            Parsed::Ok(v) => Ok((Token::Integer, Val::Long(v))),
            Parsed::Overflow => {
                if text.len() > 380 {
                    return Err(self.throw(&format!("JSON integer {text} is too large to parse.")));
                }
                Ok((Token::Integer, Val::Big(text.into())))
            }
            Parsed::Invalid => match parse_double(text) {
                Some(d) => Ok((Token::Float, Val::Double(d))),
                None => Err(self.throw(&format!("Input string '{text}' is not a valid number."))),
            },
        }
    }

    /// `ThrowReaderError`: the token becomes `Undefined` first.
    fn throw(&mut self, message: &str) -> Fail {
        // A scalar token: setting it cannot fail.
        let _ = self.set_token(Token::Undefined, Val::Null, false);
        self.reader_error(message)
    }
}
