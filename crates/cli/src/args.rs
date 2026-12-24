//! The one reading of a command's words: `--name=value`, bare `--name`, and the rest. A flag the
//! command does not know, or one given twice, is refused, so a typo or a leftover of a pasted line
//! never runs something other than what was asked.

use std::collections::BTreeMap;

/// A command's words, sorted.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Args<'a> {
    /// The flags by name; a switch has no value.
    flags: BTreeMap<&'a str, Option<&'a str>>,
    /// The words that are not flags, in order.
    pub(crate) rest: Vec<&'a str>,
}

impl<'a> Args<'a> {
    /// Reads `words`, whose flags may only be `values` (`--name=value`) and `switches` (`--name`),
    /// each given once; `None` for any other flag.
    pub(crate) fn read(words: &[&'a str], values: &[&str], switches: &[&str]) -> Option<Self> {
        let mut read = Self::default();
        for word in words {
            let Some(flag) = word.strip_prefix("--") else {
                read.rest.push(word);
                continue;
            };
            let (known, name, value) = flag
                .split_once('=')
                .map_or((switches, flag, None), |(name, v)| (values, name, Some(v)));
            if !known.contains(&name) || read.flags.insert(name, value).is_some() {
                return None;
            }
        }
        Some(read)
    }

    /// The value of `--name=value`, if given.
    pub(crate) fn value(&self, name: &str) -> Option<&'a str> {
        self.flags.get(name).copied().flatten()
    }

    /// The words of a command that takes one and, after it, the configuration file (the default
    /// one if left out); `None` for any other count.
    pub(crate) fn word_and_config(&self) -> Option<(&'a str, &'a str)> {
        match self.rest.as_slice() {
            [word] => Some((word, crate::DEFAULT_CONFIG)),
            [word, path] => Some((word, path)),
            _ => None,
        }
    }

    /// Whether the switch `--name` was given.
    pub(crate) fn has(&self, name: &str) -> bool {
        self.flags.get(name) == Some(&None)
    }
}

#[cfg(test)]
#[path = "args_tests.rs"]
mod tests;
