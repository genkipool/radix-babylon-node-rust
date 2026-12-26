//! How `radixd run` writes to the log: one place that gives every line its severity, so that
//! `journalctl -u radixd -p warning` shows what needs a look and leaves the rest out.
//!
//! Under systemd the severity goes as the `<N>` prefix the journal takes off and keeps as the
//! line's priority (`sd-daemon(3)`); on a terminal or in a file nothing is added.

use std::io::Write as _;
use std::os::fd::AsFd as _;
use std::os::unix::fs::MetadataExt as _;
use std::sync::OnceLock;

use radixd_i18n::{Arg, Catalog};

/// How much a line matters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    /// Something asked for does not work until somebody acts.
    Error,
    /// Out of the ordinary: radixd goes on, and it may need a look.
    Warning,
    /// The normal course of things.
    Info,
}

impl Level {
    /// Syslog's number.
    const fn number(self) -> &'static str {
        match self {
            Self::Error => "3",
            Self::Warning => "4",
            Self::Info => "6",
        }
    }
}

/// The severity of the message `id` of the catalog.
#[must_use]
pub fn level_of(id: &str) -> Level {
    match id {
        "run-cannot-start"
        | "run-wal-in-use"
        | "run-wal-conflict"
        | "run-wal-unread"
        | "run-wal-left"
        | "run-api-stopped"
        | "run-no-audit"
        | "run-no-public"
        | "run-no-index-store"
        | "run-no-index-api"
        | "run-no-index-node-config"
        | "run-public-no-certificate"
        | "run-index-pruned"
        | "run-index-overtaken"
        | "run-index-seed-error"
        | "run-index-clear-error"
        | "run-index-reopen-error"
        | "run-index-no-node-db"
        | "run-api-fault"
        | "run-submission-fault"
        | "run-connection-fault" => Level::Error,
        "run-ended-alone"
        | "run-exited"
        | "run-health-out-of-sync"
        | "run-health-unknown"
        | "run-health-unreachable"
        | "run-health-refused"
        | "run-health-silent"
        | "run-hung"
        | "run-killed"
        | "run-admin-refused"
        | "run-reload-refused"
        | "run-no-metrics"
        | "run-class-data-off"
        | "run-public-no-limits"
        | "run-public-certificate-kept"
        | "run-index-not-built"
        | "run-index-sync-error"
        | "run-index-cleared-leftovers"
        | "run-index-cleared-other-format"
        | "run-index-refilling" => Level::Warning,
        _ => Level::Info,
    }
}

/// `text` as it is written: each of its lines with the severity in front when it goes to the
/// journal, which gives every line its own priority.
#[must_use]
pub fn marked(level: Level, text: &str, journal: bool) -> String {
    let mut out = String::with_capacity(text.len() + 4);
    for line in text.split_inclusive('\n') {
        if journal {
            out.extend(["<", level.number(), ">"]);
        }
        out.push_str(line);
    }
    out
}

/// Whether `stream` (`$JOURNAL_STREAM`, `device:inode`) names the file with these numbers.
fn names(stream: &str, device: u64, inode: u64) -> bool {
    stream == format!("{device}:{inode}")
}

/// Whether this process's standard error is the journal's own stream: `$JOURNAL_STREAM` alone
/// does not say so, because a redirected child inherits it too.
fn to_journal() -> bool {
    static JOURNAL: OnceLock<bool> = OnceLock::new();
    *JOURNAL.get_or_init(|| {
        let Ok(stream) = std::env::var("JOURNAL_STREAM") else {
            return false;
        };
        (std::io::stderr().as_fd().try_clone_to_owned())
            .and_then(|fd| std::fs::File::from(fd).metadata())
            .is_ok_and(|m| names(&stream, m.dev(), m.ino()))
    })
}

/// Writes `text` as it is to standard error. A closed pipe is not worth a panic.
pub fn write(level: Level, text: &str) {
    let _ = std::io::stderr().write_all(marked(level, text, to_journal()).as_bytes());
}

/// Writes one line of the service's log.
pub fn tell(level: Level, text: &str) {
    write(level, &format!("radixd: {text}\n"));
}

/// Writes the catalog's message `id`, with its own severity.
pub fn say(catalog: &Catalog, id: &str, args: &[(&str, Arg<'_>)]) {
    tell(level_of(id), &catalog.text(id, args));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_line_carries_its_severity_only_towards_the_journal() {
        assert_eq!(marked(Level::Warning, "a\nb\n", true), "<4>a\n<4>b\n");
        assert_eq!(marked(Level::Error, "a", true), "<3>a");
        assert_eq!(marked(Level::Info, "a\n", true), "<6>a\n");
        assert_eq!(marked(Level::Info, "", true), "");
        assert_eq!(marked(Level::Error, "a\nb\n", false), "a\nb\n");
    }

    #[test]
    fn only_the_very_stream_of_the_journal_is_the_journal() {
        assert!(names("8:1234", 8, 1234));
        for other in ["8:1235", "9:1234", "8", "", "8:1234 "] {
            assert!(!names(other, 8, 1234), "{other}");
        }
    }

    /// A message renamed in the catalog must not fall back to `Info` unseen.
    #[test]
    fn every_message_with_a_severity_of_its_own_is_in_the_catalog() {
        let source = include_str!("service_log.rs");
        let table = source.split("match id {").nth(1).unwrap();
        let table = table.split("_ => Level::Info").next().unwrap();
        let ids: Vec<&str> = table.split('"').skip(1).step_by(2).collect();
        assert!(ids.len() > 20, "{ids:?}");
        for lang in radixd_i18n::Lang::ALL {
            let catalog = Catalog::new(lang).unwrap();
            for id in &ids {
                assert!(catalog.has(id), "{lang:?}: {id}");
            }
        }
        assert_eq!(level_of("run-cannot-start"), Level::Error);
        assert_eq!(level_of("run-exited"), Level::Warning);
        assert_eq!(level_of("run-started"), Level::Info);
    }
}
