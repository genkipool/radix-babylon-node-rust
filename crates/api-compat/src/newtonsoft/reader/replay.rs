//! `JTokenReader`: reading back tokens already loaded.

use super::*;

// --- JTokenReader ---------------------------------------------------------------------

impl Reader {
    /// `JTokenReader.Read`: the next loaded token, with its line information (an end token
    /// has its container's).
    pub(super) fn replay_read(&mut self) -> R<bool> {
        let Some(replay) = self.replay.as_mut() else {
            return Ok(false);
        };
        let Some(next) = replay.tokens.get(replay.next).cloned() else {
            self.set_token(Token::None, Val::Null, false)?;
            return Ok(false);
        };
        replay.next += 1;
        match next.token {
            Token::StartObject | Token::StartArray | Token::StartConstructor => {
                replay.open.push((next.line, next.position));
                (replay.line, replay.position) = (next.line, next.position);
            }
            Token::EndObject | Token::EndArray | Token::EndConstructor => {
                (replay.line, replay.position) = replay.open.pop().unwrap_or_default();
            }
            _ => (replay.line, replay.position) = (next.line, next.position),
        }
        self.set_token(next.token, next.value, true)?;
        Ok(true)
    }

    /// `JsonReader.ReadAsString` and `ReadAsBoolean` as the base reader has them (what a
    /// `JTokenReader` uses): the next token, converted.
    pub(super) fn replay_read_as(&mut self, kind: ReadType) -> R<()> {
        if !self.replay_read()? {
            return Ok(());
        }
        while self.token == Token::Comment {
            if !self.replay_read()? {
                return Ok(());
            }
        }
        let token = self.token;
        if matches!(token, Token::Null | Token::EndArray) {
            return Ok(());
        }
        let primitive = matches!(
            token,
            Token::Integer
                | Token::Float
                | Token::String
                | Token::Boolean
                | Token::Undefined
                | Token::Null
                | Token::Date
        );
        match kind {
            ReadType::Read => Ok(()),
            ReadType::String => {
                if token == Token::String {
                    return Ok(());
                }
                if primitive && self.value != Val::Null {
                    let text = super::super::bind::net_text(&self.value);
                    return self.set_token(Token::String, Val::Str(text), false);
                }
                Err(self.reader_error(&format!("Error reading string. Unexpected token: {token}.")))
            }
            ReadType::Boolean => match (token, self.value.clone()) {
                (Token::Integer | Token::Float, value) => {
                    let b = match value {
                        Val::Big(s) => !s.trim_start_matches(['-', '0']).is_empty(),
                        Val::Long(n) => n != 0,
                        Val::Double(d) => d != 0.0,
                        _ => false,
                    };
                    self.set_token(Token::Boolean, Val::Bool(b), false)
                }
                (Token::String, Val::Str(s)) => self.read_boolean_string(&s),
                (Token::Boolean, _) => Ok(()),
                _ => Err(self.reader_error(&format!(
                    "Error reading boolean. Unexpected token: {token}."
                ))),
            },
            // Not asked of a loaded object by the request types.
            ReadType::Int32 | ReadType::DateTime => Err(self.reader_error(&format!(
                "Error reading {kind:?}. Unexpected token: {token}."
            ))),
        }
    }
}
