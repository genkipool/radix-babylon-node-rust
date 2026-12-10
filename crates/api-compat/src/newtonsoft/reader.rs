//! `JsonTextReader` and its base `JsonReader`: tokens, the reader's state, its path and
//! position, and the errors they raise, as Newtonsoft 13.0.3 has them.

use super::dotnet::{
    Parsed, int_try_parse, is_letter_or_digit, is_number, is_white_space, parse_bool,
    parse_date_time, parse_double, parse_radix, unit,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Token {
    None,
    StartObject,
    StartArray,
    PropertyName,
    Comment,
    Integer,
    Float,
    String,
    Boolean,
    Null,
    Undefined,
    EndObject,
    EndArray,
    EndConstructor,
    Date,
}

impl Token {
    pub(super) fn is_start(self) -> bool {
        matches!(self, Self::StartObject | Self::StartArray)
    }
}

impl std::fmt::Display for Token {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(self, f)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum State {
    Start,
    Property,
    ObjectStart,
    Object,
    ArrayStart,
    Array,
    PostValue,
    Constructor,
    Finished,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Container {
    None,
    Object,
    Array,
    Constructor,
}

#[derive(Clone, Debug)]
pub(super) struct Position {
    kind: Container,
    pub(super) position: i64,
    property: Option<String>,
}

impl Position {
    fn new(kind: Container) -> Self {
        Self {
            kind,
            position: -1,
            property: None,
        }
    }

    /// `new JsonPosition()`: a zeroed struct.
    fn zero() -> Self {
        Self {
            kind: Container::None,
            position: 0,
            property: None,
        }
    }

    fn has_index(&self) -> bool {
        matches!(self.kind, Container::Array | Container::Constructor)
    }

    fn write(&self, out: &mut String) {
        match self.kind {
            Container::Object => {
                let name = self.property.as_deref().unwrap_or_default();
                const SPECIAL: &[char] = &[
                    '.', ' ', '\'', '/', '"', '[', ']', '(', ')', '\t', '\n', '\r', '\u{c}',
                    '\u{8}', '\\', '\u{85}', '\u{2028}', '\u{2029}',
                ];
                if name.contains(SPECIAL) {
                    out.push_str("['");
                    for c in name.chars() {
                        match c {
                            '\'' => out.push_str("\\'"),
                            '\\' => out.push_str("\\\\"),
                            '\n' => out.push_str("\\n"),
                            '\r' => out.push_str("\\r"),
                            '\t' => out.push_str("\\t"),
                            '\u{c}' => out.push_str("\\f"),
                            '\u{8}' => out.push_str("\\b"),
                            '\u{85}' | '\u{2028}' | '\u{2029}' => {
                                out.push_str(&format!("\\u{:04x}", u32::from(c)));
                            }
                            c if u32::from(c) < 0x20 => {
                                out.push_str(&format!("\\u{:04x}", u32::from(c)));
                            }
                            c => out.push(c),
                        }
                    }
                    out.push_str("']");
                } else {
                    if !out.is_empty() {
                        out.push('.');
                    }
                    out.push_str(name);
                }
            }
            Container::Array | Container::Constructor => {
                out.push_str(&format!("[{}]", self.position));
            }
            Container::None => {}
        }
    }
}

/// A token's value.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Val {
    Null,
    Str(String),
    Long(i64),
    /// An integer beyond `long`, as written.
    Big(String),
    Double(f64),
    Bool(bool),
    /// A date read from text: milliseconds since 1970 and the text.
    Date(i64, String),
}

/// An exception: a `JsonReaderException` or a `JsonSerializationException`, with its message.
#[derive(Debug, Clone)]
pub(super) struct Fail {
    pub(super) serialization: bool,
    pub(super) message: String,
    /// Already recorded: the read ends without recording it again (see `Binder::create_list`).
    pub(super) abort: bool,
}

pub(super) type R<T> = Result<T, Fail>;

/// What a `ReadAs…` asks for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum ReadType {
    Read,
    Int32,
    String,
    Boolean,
    DateTime,
}

const MAX_DEPTH: usize = 64;

#[derive(Debug)]
pub(super) struct Reader {
    chars: Vec<u16>,
    pos: usize,
    line: usize,
    line_start: usize,
    pub(super) token: Token,
    pub(super) value: Val,
    pub(super) state: State,
    current: Position,
    stack: Vec<Position>,
    exceeded: bool,
    text: Vec<u16>,
    /// `JTokenReader` over a loaded object: its tokens replayed, see [`Reader::replay`].
    replay: Option<Replay>,
}

/// A loaded token and the line information `JObject.Load` gave it.
#[derive(Clone, Debug)]
pub(super) struct Replayed {
    pub(super) token: Token,
    pub(super) value: Val,
    pub(super) line: usize,
    pub(super) position: usize,
}

#[derive(Debug)]
struct Replay {
    tokens: Vec<Replayed>,
    next: usize,
    /// The current token's line information.
    line: usize,
    position: usize,
    /// Each open container's own, which an end token reports.
    open: Vec<(usize, usize)>,
}

impl Reader {
    pub(super) fn new(body: &str) -> Self {
        Self {
            chars: body.encode_utf16().collect(),
            pos: 0,
            line: 1,
            line_start: 0,
            token: Token::None,
            value: Val::Null,
            state: State::Start,
            current: Position::new(Container::None),
            stack: Vec::new(),
            exceeded: false,
            text: Vec::new(),
            replay: None,
        }
    }

    /// A `JTokenReader` over `tokens` (a loaded object, start to end): paths start at the
    /// object, and positions are those its tokens had in the body.
    pub(super) fn replay(tokens: Vec<Replayed>) -> Self {
        let mut reader = Self::new("");
        reader.replay = Some(Replay {
            tokens,
            next: 0,
            line: 0,
            position: 0,
            open: Vec::new(),
        });
        reader
    }

    // --- JsonReader ---------------------------------------------------------------------

    fn ch(&self, at: usize) -> u16 {
        self.chars.get(at).copied().unwrap_or(0)
    }

    fn at_end(&self, at: usize) -> bool {
        at >= self.chars.len()
    }

    /// `EnsureChars(relative)`: whether that many more characters are there.
    fn ensure(&self, relative: usize) -> bool {
        self.pos + relative < self.chars.len()
    }

    pub(super) fn line_position(&self) -> usize {
        if let Some(replay) = &self.replay {
            return replay.position;
        }
        self.pos - self.line_start
    }

    pub(super) fn line_number(&self) -> usize {
        if let Some(replay) = &self.replay {
            return replay.line;
        }
        if self.state == State::Start && self.line_position() == 0 && self.token != Token::Comment {
            0
        } else {
            self.line
        }
    }

    pub(super) fn depth(&self) -> usize {
        let depth = self.stack.len();
        if self.token.is_start() || self.current.kind == Container::None {
            depth
        } else {
            depth + 1
        }
    }

    pub(super) fn path(&self) -> String {
        if self.current.kind == Container::None {
            return String::new();
        }
        let inside = !matches!(self.state, State::ArrayStart | State::ObjectStart);
        let mut out = String::new();
        for p in &self.stack {
            p.write(&mut out);
        }
        if inside {
            self.current.write(&mut out);
        }
        out
    }

    pub(super) fn position_at(&self, depth: usize) -> i64 {
        self.stack
            .get(depth)
            .map_or(self.current.position, |p| p.position)
    }

    /// `JsonPosition.FormatMessage` with the reader's path and position.
    pub(super) fn format(&self, message: &str) -> String {
        format_message(
            &self.path(),
            self.line_number(),
            self.line_position(),
            message,
        )
    }

    pub(super) fn reader_error(&self, message: &str) -> Fail {
        Fail {
            abort: false,
            serialization: false,
            message: self.format(message),
        }
    }

    pub(super) fn serialization_error(&self, message: &str) -> Fail {
        Fail {
            abort: false,
            serialization: true,
            message: self.format(message),
        }
    }

    fn unexpected(&self, c: u16) -> Fail {
        self.reader_error(&format!(
            "Unexpected character encountered while parsing value: {}.",
            unit(c)
        ))
    }

    fn unexpected_end(&self) -> Fail {
        self.reader_error("Unexpected end when reading JSON.")
    }

    fn push(&mut self, kind: Container) -> R<()> {
        self.update_scope();
        if self.current.kind == Container::None {
            self.current = Position::new(kind);
        } else {
            let outer = std::mem::replace(&mut self.current, Position::new(kind));
            self.stack.push(outer);
            if self.depth() + 1 > MAX_DEPTH && !self.exceeded {
                self.exceeded = true;
                return Err(self.reader_error("The reader's MaxDepth of 64 has been exceeded."));
            }
        }
        Ok(())
    }

    fn pop(&mut self) -> Container {
        let old = match self.stack.pop() {
            Some(outer) => std::mem::replace(&mut self.current, outer),
            None => std::mem::replace(&mut self.current, Position::zero()),
        };
        if self.depth() <= MAX_DEPTH {
            self.exceeded = false;
        }
        old.kind
    }

    pub(super) fn set_token(&mut self, token: Token, value: Val, update_index: bool) -> R<()> {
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

    fn set(&mut self, token: Token) -> R<()> {
        self.set_token(token, Val::Null, true)
    }

    fn set_post_value_state(&mut self, update_index: bool) {
        self.state = if self.current.kind == Container::None {
            State::Finished
        } else {
            State::PostValue
        };
        if update_index {
            self.update_scope();
        }
    }

    fn update_scope(&mut self) {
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

    fn set_state_based_on_current(&mut self) {
        self.state = match self.current.kind {
            Container::Object => State::Object,
            Container::Array => State::Array,
            Container::Constructor => State::Constructor,
            Container::None => State::Finished,
        };
    }

    /// `Skip`: past the current token's value, or its whole object or array.
    pub(super) fn skip(&mut self) -> R<()> {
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
    pub(super) fn read_to_content(&mut self) -> R<bool> {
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

    pub(super) fn read(&mut self) -> R<bool> {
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
    pub(super) fn read_as(&mut self, kind: ReadType) -> R<()> {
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
    fn read_signed(&mut self, kind: ReadType, ch: char) -> R<()> {
        match ch {
            '-' if self.ensure(1) && self.ch(self.pos + 1) == u16::from(b'I') => {
                self.parse_constant("-Infinity", kind)
            }
            '-' => self.parse_number(kind),
            'I' => self.parse_constant("Infinity", kind),
            _ => self.parse_constant("NaN", kind),
        }
    }

    fn read_boolean_string(&mut self, s: &str) -> R<()> {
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
        match super::dotnet::parse_integer(&s) {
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

    fn process_value_comma(&mut self) -> R<()> {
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

    fn parse_post_value(&mut self, ignore_comments: bool) -> R<bool> {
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

    fn parse_object(&mut self) -> R<bool> {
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

    fn parse_value(&mut self) -> R<bool> {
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

    /// `n`: `null`, or a `new X()` constructor, which is not read here.
    fn parse_value_n(&mut self) -> R<()> {
        if !self.ensure(1) {
            self.pos += 1;
            return Err(self.unexpected_end());
        }
        match self.ch(self.pos + 1) {
            next if next == u16::from(b'u') => {
                self.parse_literal("null", Token::Null, Val::Null, "Error parsing null value.")
            }
            _ => Err(self.unexpected(self.ch(self.pos))),
        }
    }

    fn process_line_feed(&mut self) {
        self.pos += 1;
        self.line += 1;
        self.line_start = self.pos;
    }

    fn process_carriage_return(&mut self) {
        self.pos += 1;
        let has_next = self.ensure(1);
        if has_next && self.ch(self.pos) == u16::from(b'\n') {
            self.pos += 1;
        }
        self.line += 1;
        self.line_start = self.pos;
    }

    fn eat_whitespace(&mut self) {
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

    fn parse_comment(&mut self, set_token: bool) -> R<()> {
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
    fn match_value_with_trailing_separator(&mut self, value: &str) -> R<bool> {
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
            ')' => self.state == State::Constructor,
            _ => is_white_space(c),
        }
    }

    fn parse_literal(&mut self, text: &str, token: Token, value: Val, error: &str) -> R<()> {
        if self.match_value_with_trailing_separator(text)? {
            self.set_token(token, value, true)
        } else {
            Err(self.reader_error(error))
        }
    }

    /// `NaN`, `Infinity` and `-Infinity`.
    fn parse_constant(&mut self, text: &str, kind: ReadType) -> R<()> {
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

    fn parse_string(&mut self, quote: u16, kind: ReadType) -> R<()> {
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

    fn read_string_into_buffer(&mut self, quote: u16) -> R<()> {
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

    fn parse_number(&mut self, kind: ReadType) -> R<()> {
        let start = self.pos;
        let first = self.ch(start);
        let mut at = start;
        loop {
            let c = self.ch(at);
            if c == 0 && self.at_end(at) {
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

    /// The last string read, as text.
    pub(super) fn text(&self) -> String {
        String::from_utf16_lossy(&self.text)
    }
}

fn is_identifier(c: u16) -> bool {
    is_letter_or_digit(c) || c == u16::from(b'_') || c == u16::from(b'$')
}

// --- JTokenReader ---------------------------------------------------------------------

impl Reader {
    /// `JTokenReader.Read`: the next loaded token, with its line information (an end token
    /// has its container's).
    fn replay_read(&mut self) -> R<bool> {
        let Some(replay) = self.replay.as_mut() else {
            return Ok(false);
        };
        let Some(next) = replay.tokens.get(replay.next).cloned() else {
            self.set_token(Token::None, Val::Null, false)?;
            return Ok(false);
        };
        replay.next += 1;
        match next.token {
            Token::StartObject | Token::StartArray => {
                replay.open.push((next.line, next.position));
                (replay.line, replay.position) = (next.line, next.position);
            }
            Token::EndObject | Token::EndArray => {
                (replay.line, replay.position) = replay.open.pop().unwrap_or_default();
            }
            _ => (replay.line, replay.position) = (next.line, next.position),
        }
        self.set_token(next.token, next.value, true)?;
        Ok(true)
    }

    /// `JsonReader.ReadAsString` and `ReadAsBoolean` as the base reader has them (what a
    /// `JTokenReader` uses): the next token, converted.
    fn replay_read_as(&mut self, kind: ReadType) -> R<()> {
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
                    let text = super::bind::net_text(&self.value);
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

/// `JsonPosition.FormatMessage`.
pub(super) fn format_message(path: &str, line: usize, position: usize, message: &str) -> String {
    let mut out = message.to_owned();
    if !out.ends_with('\n') {
        out = out.trim().to_owned();
        if !out.ends_with('.') {
            out.push('.');
        }
        out.push(' ');
    }
    format!("{out}Path '{path}', line {line}, position {position}.")
}
