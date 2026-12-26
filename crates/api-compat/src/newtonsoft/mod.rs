//! How the Gateway (C# 1.10.7) reads a request body, ported so radixd reads it the same way.
//!
//! The Gateway reads bodies with Newtonsoft.Json 13.0.3 behind ASP.NET Core 8's
//! `NewtonsoftJsonInputFormatter`, and only when that read raises no error does it run its
//! FluentValidation rules (see [`crate::validation`]). Newtonsoft is lenient: it converts `"10"` to
//! 10, `1.5` to 2 for a `long`, `""` to null, `[1]` to `["1"]`, takes single quotes, comments,
//! bare property names and trailing commas, matches property names in any case, keeps the last
//! of a repeated property and stops reading after the body's object. When it cannot convert,
//! it reports where (its "Path 'x', line 1, position 13.") and goes on reading, so one body can
//! raise several errors, sometimes odd ones from its error recovery.
//!
//! The port follows the original's code paths (`JsonTextReader`, `JsonReader` and the parts of
//! `JsonSerializerInternalReader`, `StringEnumConverter` and `EnumUtils` the request types use),
//! so the converted values, the error texts and their ModelState keys come out the same.
//! `key_json` is read as `JsonSubtypes` reads it (the object loaded, then read again as the
//! subtype its `kind` names; see `bind/subtypes.rs`). What it leaves out: `new Date(...)`
//! constructors, `$type`/`$ref` metadata properties, and dates: Newtonsoft's `JObject.Load`
//! would turn a `key_json` text that looks like a date into a `DateTime`, which the SDK then
//! may write back in another form (not checked against the Gateway: radixd keeps the text).

mod bind;
mod dotnet;
mod reader;

pub(crate) use dotnet::days_from_civil;

pub(crate) use bind::{BASE_MARK, Class, Family, Field, Names, Ty, bind, bind_whole};

/// ModelState keys and their errors, in the order the Gateway lists them.
pub(crate) type ModelErrors = Vec<(String, Vec<String>)>;

/// The Gateway's order of ModelState entries (`ModelStateDictionary`'s enumerator): a tree of
/// key segments split before each `.` and `[`, children sorted by length and then by
/// case-insensitive text, walked breadth first. Errors under one key keep their order, and keys
/// that differ only in case share an entry (the first one's spelling).
#[must_use]
pub(crate) fn model_state_order(errors: Vec<(String, String)>) -> ModelErrors {
    struct Node {
        segment: String,
        key: Option<String>,
        errors: Vec<String>,
        children: Vec<Node>,
    }
    fn insert(node: &mut Node, segments: &[String], key: &str, error: String) {
        let Some((first, rest)) = segments.split_first() else {
            node.key.get_or_insert_with(|| key.to_owned());
            node.errors.push(error);
            return;
        };
        let upper = first.to_uppercase();
        let at = node
            .children
            .binary_search_by(|c| {
                c.segment
                    .len()
                    .cmp(&first.len())
                    .then_with(|| c.segment.to_uppercase().cmp(&upper))
            })
            .unwrap_or_else(|at| {
                node.children.insert(
                    at,
                    Node {
                        segment: first.clone(),
                        key: None,
                        errors: Vec::new(),
                        children: Vec::new(),
                    },
                );
                at
            });
        insert(&mut node.children[at], rest, key, error);
    }
    let mut root = Node {
        segment: String::new(),
        key: None,
        errors: Vec::new(),
        children: Vec::new(),
    };
    for (key, error) in errors {
        insert(&mut root, &segments(&key), &key, error);
    }
    let mut out = Vec::new();
    let mut queue = std::collections::VecDeque::from([root]);
    let mut first = true;
    while let Some(mut node) = queue.pop_front() {
        if first {
            first = false;
            if let Some(key) = node.key.take() {
                out.push((key, std::mem::take(&mut node.errors)));
            }
        }
        for mut child in std::mem::take(&mut node.children) {
            if let Some(key) = child.key.take() {
                out.push((key, std::mem::take(&mut child.errors)));
            }
            if !child.children.is_empty() {
                queue.push_back(child);
            }
        }
    }
    out
}

/// A key's segments: split at each `.` (dropped) and before each `[` (kept).
fn segments(key: &str) -> Vec<String> {
    if key.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut current = String::new();
    for c in key.chars() {
        match c {
            '.' => out.push(std::mem::take(&mut current)),
            '[' => {
                out.push(std::mem::take(&mut current));
                current.push('[');
            }
            _ => current.push(c),
        }
    }
    out.push(current);
    out
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;

/// A `DateTime` the reader accepted, as milliseconds since 1970.
#[must_use]
pub(crate) fn date_ms(text: &str) -> Option<i64> {
    dotnet::parse_date_time(text)
}
