//! `JsonPosition`: one level of the reader's path, and how it prints.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Container {
    None,
    Object,
    Array,
    Constructor,
}

#[derive(Clone, Debug)]
pub(super) struct Position {
    pub(super) kind: Container,
    pub(super) position: i64,
    pub(super) property: Option<String>,
}

impl Position {
    pub(super) fn new(kind: Container) -> Self {
        Self {
            kind,
            position: -1,
            property: None,
        }
    }

    /// `new JsonPosition()`: a zeroed struct.
    pub(super) fn zero() -> Self {
        Self {
            kind: Container::None,
            position: 0,
            property: None,
        }
    }

    pub(super) fn has_index(&self) -> bool {
        matches!(self.kind, Container::Array | Container::Constructor)
    }

    pub(super) fn write(&self, out: &mut String) {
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
