//! `JsonTextReader`'s line breaks, whitespace and comments.

use super::*;

impl Reader {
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

    /// `CheckAdditionalContent`: whether only whitespace and comments follow.
    pub(in crate::newtonsoft) fn nothing_left(&mut self) -> R<bool> {
        self.eat_whitespace();
        while self.ch(self.pos) == u16::from(b'/') {
            self.parse_comment(false)?;
            self.eat_whitespace();
        }
        Ok(self.at_end(self.pos))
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
}
