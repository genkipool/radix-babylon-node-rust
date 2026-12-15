//! `JsonTextReader` and its base `JsonReader`: tokens, the reader's state, its path and
//! position, and the errors they raise, as Newtonsoft 13.0.3 has them.

use super::dotnet::{
    Parsed, int_try_parse, is_letter_or_digit, is_number, is_white_space, parse_bool,
    parse_date_time, parse_double, parse_radix, unit,
};

mod lexemes;
mod parse;
mod read;
mod replay;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Token {
    None,
    StartObject,
    StartArray,
    StartConstructor,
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
        matches!(
            self,
            Self::StartObject | Self::StartArray | Self::StartConstructor
        )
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
    ConstructorStart,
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

/// ASP.NET Core's `MaxDepth` for its Newtonsoft input formatter (Newtonsoft's own is 64).
const MAX_DEPTH: usize = 32;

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
        let inside = !matches!(
            self.state,
            State::ArrayStart | State::ObjectStart | State::ConstructorStart
        );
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
                return Err(self.reader_error("The reader's MaxDepth of 32 has been exceeded."));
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

    /// The last string read, as text.
    pub(super) fn text(&self) -> String {
        String::from_utf16_lossy(&self.text)
    }
}

fn is_identifier(c: u16) -> bool {
    is_letter_or_digit(c) || c == u16::from(b'_') || c == u16::from(b'$')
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
