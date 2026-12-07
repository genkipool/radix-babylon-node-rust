//! Class data sharing (`AppCDS`) for the Java node: the JVM writes an archive of the classes it
//! loaded when one run exits, and maps it on the next runs instead of loading those classes again.
//!
//! The archive is valid for one JVM and one set of jars only. A stamp next to it records which:
//! when the JVM or a jar changes, the stamp no longer matches and the archive is made again. The
//! JVM checks the archive itself too and ignores one that does not fit, so a wrong decision here
//! costs speed, never correctness.

/// Written first in the stamp; a new layout of the stamp changes it.
pub const STAMP_FORMAT: &str = "radixd-class-data-v1";

/// A file the archive depends on, as the file system describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileId {
    /// Its path.
    pub path: String,
    /// Its size in bytes.
    pub size: u64,
    /// Its modification time, in seconds since the epoch.
    pub modified: i64,
}

/// What the archive was made for: the JVM binary, its class library and the node's jars.
#[must_use]
pub fn fingerprint(java: &FileId, modules: &FileId, jars: &[FileId]) -> String {
    let mut lines = vec![STAMP_FORMAT.to_owned()];
    for f in std::iter::once(java)
        .chain(std::iter::once(modules))
        .chain(jars)
    {
        lines.push(format!("{} {} {}", f.size, f.modified, f.path));
    }
    lines.join("\n") + "\n"
}

/// What the file system says about the archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveState {
    /// The stamp's text, if there is a stamp.
    pub stamp: Option<String>,
    /// The archive exists and was written after the stamp.
    pub archive_after_stamp: bool,
    /// The directory, and the archive if it exists, belong to this user and nobody else can
    /// write them. The JVM maps the archive into the node: another user must not be able to
    /// change it.
    pub private: bool,
}

/// What to do on this run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClassData {
    /// Neither make nor use an archive.
    Off,
    /// Map the archive that matches this JVM and these jars.
    Use,
    /// Write a new stamp, and have the JVM write the archive when it exits.
    Make,
}

/// The decision. Without a fingerprint, with a path the JVM options cannot carry, or in a
/// directory others can write, nothing is made or used.
#[must_use]
pub fn decide(archive: &str, fingerprint: Option<&str>, state: &ArchiveState) -> ClassData {
    let Some(fingerprint) = fingerprint else {
        return ClassData::Off;
    };
    if archive.is_empty() || archive.contains(char::is_whitespace) || !state.private {
        return ClassData::Off;
    }
    if state.archive_after_stamp && state.stamp.as_deref() == Some(fingerprint) {
        ClassData::Use
    } else {
        ClassData::Make
    }
}

/// The JVM option for the decision, if any.
#[must_use]
pub fn jvm_option(choice: ClassData, archive: &str) -> Option<String> {
    match choice {
        ClassData::Off => None,
        ClassData::Use => Some(format!("-XX:SharedArchiveFile={archive}")),
        // Making the archive warns once for every class it leaves out (signed jars, old class
        // files): over a thousand lines that are not a problem. Errors still show.
        ClassData::Make => Some(format!(
            "-XX:ArchiveClassesAtExit={archive} -Xlog:cds*=error"
        )),
    }
}

/// Puts `option` first in `JAVA_OPTS`: the environment file's value when it sets one, otherwise
/// the inherited one, so no option the operator set is lost.
pub fn add_jvm_option(env: &mut Vec<(String, String)>, inherited: Option<&str>, option: &str) {
    if let Some((_, value)) = env.iter_mut().rev().find(|(k, _)| k == "JAVA_OPTS") {
        *value = format!("{option} {value}");
        return;
    }
    let value = match inherited {
        Some(v) if !v.is_empty() => format!("{option} {v}"),
        _ => option.to_owned(),
    };
    env.push(("JAVA_OPTS".to_owned(), value));
}

#[cfg(test)]
#[path = "class_data_tests.rs"]
mod tests;
