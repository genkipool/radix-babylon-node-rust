//! The file system side of class data sharing: what the archive depends on, whether it is safe
//! to use, and the stamp written before a run that makes it.

use std::fs;
use std::os::unix::fs::{DirBuilderExt as _, MetadataExt as _};
use std::path::{Path, PathBuf};

use radix_babylon_node_rust::class_data::{
    self, ArchiveState, ClassData, FileId, add_jvm_option, decide, jvm_option,
};
use radix_babylon_node_rust::{Launch, service_log};
use radixd_i18n::{Arg, Catalog};

/// Decides for this run, writes the stamp when the archive is to be made, and adds the JVM
/// option to the launch.
pub(crate) fn prepare(archive: &str, launch: &mut Launch, catalog: &Catalog) -> ClassData {
    let path = Path::new(archive);
    let fingerprint = fingerprint(launch);
    let state = archive_state(path);
    let mut why = why_off(archive, fingerprint.is_some());
    let mut choice = decide(archive, fingerprint.as_deref(), &state);
    if choice == ClassData::Make {
        let stamp = fingerprint.as_deref().unwrap_or_default();
        let ready =
            radix_babylon_node_rust::write_whole(&stamp_path(path), stamp, 0o600).and_then(|()| {
                match fs::remove_file(path) {
                    Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
                    _ => Ok(()),
                }
            });
        if let Err(e) = ready {
            choice = ClassData::Off;
            why = ("run-class-data-not-written", e.to_string());
        }
    }
    if let Some(option) = jvm_option(choice, archive) {
        let inherited = std::env::var("JAVA_OPTS").ok();
        add_jvm_option(&mut launch.env, inherited.as_deref(), &option);
    }
    let id = match choice {
        ClassData::Use => "run-class-data-use",
        ClassData::Make => "run-class-data-make",
        ClassData::Off => "run-class-data-off",
    };
    let reason = catalog.text(why.0, &[("detail", Arg::Text(&why.1))]);
    let args = [("path", Arg::Text(archive)), ("reason", Arg::Text(&reason))];
    service_log::say(catalog, id, &args);
    choice
}

/// Why [`decide`] says no, in its own order: the message, and a detail it may name.
fn why_off(archive: &str, known: bool) -> (&'static str, String) {
    let id = if !known {
        "run-class-data-no-java"
    } else if archive.is_empty() || archive.contains(char::is_whitespace) {
        "run-class-data-bad-path"
    } else {
        "run-class-data-not-private"
    };
    (id, String::new())
}

fn stamp_path(archive: &Path) -> PathBuf {
    let mut name = archive.as_os_str().to_owned();
    name.push(".stamp");
    PathBuf::from(name)
}

/// A variable as the node will see it: the environment file's value, else the inherited one.
fn var(launch: &Launch, name: &str) -> Option<String> {
    launch
        .env
        .iter()
        .rev()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.clone())
        .or_else(|| std::env::var(name).ok())
        .filter(|v| !v.is_empty())
}

/// The JVM the start script runs: `$JAVA_HOME/bin/java`, else `java` on the `PATH`.
fn java_binary(launch: &Launch) -> Option<PathBuf> {
    let found = match var(launch, "JAVA_HOME") {
        Some(home) => Some(Path::new(&home).join("bin/java")),
        None => var(launch, "PATH")?
            .split(':')
            .map(|dir| Path::new(dir).join("java"))
            .find(|p| p.is_file()),
    }?;
    fs::canonicalize(found).ok()
}

fn file_id(path: &Path) -> Option<FileId> {
    let meta = fs::metadata(path).ok()?;
    Some(FileId {
        path: path.to_string_lossy().into_owned(),
        size: meta.len(),
        modified: meta.mtime(),
    })
}

fn fingerprint(launch: &Launch) -> Option<String> {
    let java = java_binary(launch)?;
    let modules = java.parent()?.parent()?.join("lib/modules");
    // `<dist_dir>/bin/core` -> `<dist_dir>/lib`, wherever the node runs from.
    let lib = Path::new(&launch.program).parent()?.parent()?.join("lib");
    let mut jars: Vec<PathBuf> = fs::read_dir(lib)
        .ok()?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "jar"))
        .collect();
    jars.sort();
    let jars = jars
        .iter()
        .map(|j| file_id(j))
        .collect::<Option<Vec<_>>>()?;
    Some(class_data::fingerprint(
        &file_id(&java)?,
        &file_id(&modules)?,
        &jars,
    ))
}

/// This process's user, as the kernel reports it.
fn own_uid() -> Option<u32> {
    fs::metadata("/proc/self").ok().map(|m| m.uid())
}

/// Belongs to `uid`, is not a link, and neither group nor others can write it.
fn private_to(path: &Path, uid: u32) -> bool {
    fs::symlink_metadata(path)
        .is_ok_and(|m| !m.file_type().is_symlink() && m.uid() == uid && m.mode() & 0o022 == 0)
}

fn archive_state(archive: &Path) -> ArchiveState {
    let stamp_path = stamp_path(archive);
    let dir = archive.parent().filter(|d| !d.as_os_str().is_empty());
    if let Some(d) = dir {
        // A missing directory is made private; an existing one is left as it is and checked.
        let _ = fs::DirBuilder::new().recursive(true).mode(0o700).create(d);
    }
    let private = match (own_uid(), dir) {
        (Some(uid), Some(d)) => {
            private_to(d, uid)
                && (!archive.exists() || private_to(archive, uid))
                && (!stamp_path.exists() || private_to(&stamp_path, uid))
        }
        _ => false,
    };
    let modified = |p: &Path| fs::metadata(p).and_then(|m| m.modified()).ok();
    let archive_after_stamp = match (modified(archive), modified(&stamp_path)) {
        (Some(a), Some(s)) => a >= s,
        _ => false,
    };
    ArchiveState {
        stamp: fs::read_to_string(&stamp_path).ok(),
        archive_after_stamp,
        private,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_refusal_of_the_archive_names_its_own_reason() {
        for (archive, known, id) in [
            ("/a.jsa", false, "run-class-data-no-java"),
            ("", true, "run-class-data-bad-path"),
            ("/with space.jsa", true, "run-class-data-bad-path"),
            ("/a.jsa", true, "run-class-data-not-private"),
        ] {
            assert_eq!(why_off(archive, known), (id, String::new()), "{archive}");
        }
    }
}
