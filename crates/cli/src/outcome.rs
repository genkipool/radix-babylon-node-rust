//! What a command gives back: the exit status and the text for each stream.

use radixd_i18n::{Arg, Catalog};

use crate::line;

/// What the process should print and exit with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    /// Exit status, one of [`exit`](crate::exit).
    pub code: u8,
    /// For standard output.
    pub stdout: String,
    /// For standard error.
    pub stderr: String,
}

impl Outcome {
    /// `stdout` and nothing on standard error.
    #[must_use]
    pub fn out(code: u8, stdout: String) -> Self {
        Self {
            code,
            stdout,
            stderr: String::new(),
        }
    }

    /// `stderr` and nothing on standard output.
    #[must_use]
    pub fn err(code: u8, stderr: String) -> Self {
        Self {
            code,
            stdout: String::new(),
            stderr,
        }
    }

    /// One catalog sentence on standard error: a refusal or a failure.
    #[must_use]
    pub fn refused(code: u8, catalog: &Catalog, id: &str, args: &[(&str, Arg<'_>)]) -> Self {
        Self::err(code, line(catalog.text(id, args)))
    }
}

/// Why a command stopped: a catalog message id and the one argument it names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Refusal {
    /// The catalog message.
    pub(crate) id: &'static str,
    /// The name of the message's argument.
    pub(crate) arg: &'static str,
    /// Its value.
    pub(crate) value: String,
}

impl Refusal {
    pub(crate) fn new(id: &'static str, arg: &'static str, value: impl Into<String>) -> Self {
        Self {
            id,
            arg,
            value: value.into(),
        }
    }

    /// The message on standard error, with `code`.
    pub(crate) fn outcome(&self, code: u8, catalog: &Catalog) -> Outcome {
        let args = [(self.arg, Arg::Text(&self.value))];
        Outcome::refused(code, catalog, self.id, &args)
    }
}
