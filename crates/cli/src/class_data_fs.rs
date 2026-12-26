//! The file system side of class data sharing: what the archive depends on, whether it is safe
//! to use, and the stamp written before a run that makes it.

use std::fs;
use std::io::Error;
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
    let folder = make_folder(path);
    let state = archive_state(path);
    let mut why = why_off(archive, fingerprint.as_ref().err(), folder.err());
    let fingerprint = fingerprint.ok();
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

/// Why [`decide`] says no, in its own order: the message, and a detail it may name. `unknown` is
/// why the JVM and the jars could not be looked at, and `folder` why there is no folder.
fn why_off(
    archive: &str,
    unknown: Option<&String>,
    folder: Option<Error>,
) -> (&'static str, String) {
    if let Some(detail) = unknown {
        ("run-class-data-no-java", detail.clone())
    } else if archive.is_empty() || archive.contains(char::is_whitespace) {
        ("run-class-data-bad-path", String::new())
    } else if let Some(error) = folder {
        ("run-class-data-not-written", error.to_string())
    } else {
        ("run-class-data-not-private", String::new())
    }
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
fn java_binary(launch: &Launch) -> Result<PathBuf, String> {
    let found = match var(launch, "JAVA_HOME") {
        Some(home) => Path::new(&home).join("bin/java"),
        None => var(launch, "PATH")
            .unwrap_or_default()
            .split(':')
            .map(|dir| Path::new(dir).join("java"))
            .find(|p| p.is_file())
            // Not on the `PATH`: looked for by its bare name, it is told as missing.
            .unwrap_or_else(|| PathBuf::from("java")),
    };
    fs::canonicalize(&found).map_err(|e| at(&found, &e))
}

/// An error with the path it was met at.
fn at(path: &Path, error: &Error) -> String {
    format!("{}: {error}", path.display())
}

fn file_id(path: &Path) -> Result<FileId, String> {
    let meta = fs::metadata(path).map_err(|e| at(path, &e))?;
    Ok(FileId {
        path: path.to_string_lossy().into_owned(),
        size: meta.len(),
        modified: meta.mtime(),
    })
}

/// The folder two above `file`: `<home>/bin/java` -> `<home>`.
fn home_of(file: &Path) -> &Path {
    file.ancestors().nth(2).unwrap_or(Path::new("/"))
}

/// What the archive depends on, or what of it could not be looked at and why.
fn fingerprint(launch: &Launch) -> Result<String, String> {
    let java = java_binary(launch)?;
    let modules = home_of(&java).join("lib/modules");
    // `<dist_dir>/bin/core` -> `<dist_dir>/lib`, wherever the node runs from.
    let lib = home_of(Path::new(&launch.program)).join("lib");
    let mut jars: Vec<PathBuf> = fs::read_dir(&lib)
        .map_err(|e| at(&lib, &e))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "jar"))
        .collect();
    jars.sort();
    let jars = jars
        .iter()
        .map(|j| file_id(j))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(class_data::fingerprint(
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

/// The archive's folder, when its path names one.
fn folder_of(archive: &Path) -> Option<&Path> {
    archive.parent().filter(|d| !d.as_os_str().is_empty())
}

/// A missing folder is made private; an existing one is left as it is, to be checked.
fn make_folder(archive: &Path) -> std::io::Result<()> {
    folder_of(archive).map_or(Ok(()), |d| {
        fs::DirBuilder::new().recursive(true).mode(0o700).create(d)
    })
}

fn archive_state(archive: &Path) -> ArchiveState {
    let stamp_path = stamp_path(archive);
    let dir = folder_of(archive);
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
        let missing = "java: gone".to_owned();
        let full = || Some(Error::other("disk full"));
        for (archive, unknown, folder, id, detail) in [
            ("/a.jsa", Some(&missing), full(), "no-java", "java: gone"),
            ("", None, None, "bad-path", ""),
            ("/with space.jsa", None, full(), "bad-path", ""),
            ("/a.jsa", None, full(), "not-written", "disk full"),
            ("/a.jsa", None, None, "not-private", ""),
        ] {
            let want = (format!("run-class-data-{id}"), detail.to_owned());
            let (id, detail) = why_off(archive, unknown, folder);
            assert_eq!((id.to_owned(), detail), want, "{archive}");
        }
    }

    /// What cannot be looked at is named, whichever it is, and a folder that cannot be made too.
    #[test]
    fn what_is_missing_is_named() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let launch = Launch {
            program: d.join("bin/core").display().to_string(),
            args: Vec::new(),
            cwd: "/".into(),
            env: vec![("JAVA_HOME".into(), d.join("jvm").display().to_string())],
            health_url: String::new(),
            stop_grace_ms: 0,
        };
        for (missing, is_dir) in [
            ("jvm/bin/java", false),
            ("lib", true),
            ("jvm/lib/modules", false),
        ] {
            let why = fingerprint(&launch).unwrap_err();
            let path = fs::canonicalize(d).unwrap().join(missing);
            let named = [path.clone(), d.join(missing)].map(|p| format!("{}: ", p.display()));
            assert!(named.iter().any(|n| why.starts_with(n)), "{why}");
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            if is_dir {
                fs::create_dir(&path).unwrap();
            } else {
                fs::write(&path, "").unwrap();
            }
        }
        fingerprint(&launch).unwrap();
        // A jar that is a link to nothing, and a java looked for on the `PATH`.
        let jar = d.join("lib/a.jar");
        std::os::unix::fs::symlink(d.join("gone.jar"), &jar).unwrap();
        let why = fingerprint(&launch).unwrap_err();
        assert!(why.starts_with(&format!("{}: ", jar.display())), "{why}");
        fs::remove_file(&jar).unwrap();
        let on_path = |dirs: &str| Launch {
            env: vec![
                ("JAVA_HOME".into(), String::new()),
                ("PATH".into(), dirs.into()),
            ],
            ..launch.clone()
        };
        let bin = d.join("jvm/bin");
        fingerprint(&on_path(&format!("/no/such:{}", bin.display()))).unwrap();
        let why = fingerprint(&on_path("/no/such")).unwrap_err();
        assert!(why.starts_with("java: "), "{why}");
        assert!(make_folder(&d.join("new/a.jsa")).is_ok());
        fs::write(d.join("file"), "").unwrap();
        assert!(make_folder(&d.join("file/a.jsa")).is_err());
        assert!(make_folder(Path::new("a.jsa")).is_ok());
    }
}
