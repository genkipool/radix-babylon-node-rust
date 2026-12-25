use std::os::unix::fs::PermissionsExt as _;

use super::*;

fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("radixd-files-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn a_replaced_file_keeps_its_mode_and_owner_and_a_copy_of_the_old_one() {
    let dir = scratch("replace");
    let path = dir.join("node.config");
    std::fs::write(&path, "old\n").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).unwrap();
    let before = std::fs::metadata(&path).unwrap();
    replace_atomically(&path, "old\n", "new\n").unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "new\n");
    assert_eq!(
        std::fs::read_to_string(dir.join("node.config.bak")).unwrap(),
        "old\n"
    );
    for p in [path.clone(), dir.join("node.config.bak")] {
        let m = std::fs::metadata(&p).unwrap();
        assert_eq!(m.permissions().mode() & 0o777, 0o640);
        assert_eq!((m.uid(), m.gid()), (before.uid(), before.gid()));
    }
    assert!(!dir.join(".node.config.tmp").exists());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_missing_file_is_not_created() {
    let dir = scratch("missing");
    let path = dir.join("gone");
    assert!(replace_atomically(&path, "", "x").is_err());
    assert!(!path.exists());
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A folder opens for reading too: it is refused, and nothing is written beside it.
#[test]
fn what_is_not_a_file_is_not_replaced() {
    let dir = scratch("folder");
    let path = dir.join("node.config");
    std::fs::create_dir(&path).unwrap();
    let refused = replace_atomically(&path, "", "x").unwrap_err();
    assert_eq!(refused.kind(), ErrorKind::InvalidInput);
    assert!(path.is_dir());
    assert!(!dir.join("node.config.bak").exists());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn only_root_gives_a_file_another_owner() {
    let dir = scratch("owner");
    let path = dir.join("f");
    let file = std::fs::File::create(&path).unwrap();
    let root_owned = std::fs::metadata("/").unwrap();
    let mine = std::fs::metadata(&path).unwrap();
    assert!(keep_owner(&file, &mine).is_ok());
    // Whether this may change owners depends on who runs the tests (and in which namespace):
    // either the owner changes, or the file keeps its own.
    let now = || std::fs::metadata(&path).unwrap();
    if keep_owner(&file, &root_owned).is_ok() {
        assert_eq!(
            (now().uid(), now().gid()),
            (root_owned.uid(), root_owned.gid())
        );
    } else {
        assert_eq!((now().uid(), now().gid()), (mine.uid(), mine.gid()));
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_whole_write_creates_with_its_mode_replaces_and_leaves_no_temporary() {
    let dir = scratch("whole");
    let path = dir.join("history_pruning_allowed");
    write_whole(&path, "10\n", 0o600).unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "10\n");
    let mode = std::fs::metadata(&path).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    write_whole(&path, "20\n", 0o600).unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "20\n");
    assert!(!dir.join("history_pruning_allowed.tmp").exists());
    assert!(write_whole(&dir.join("none/x"), "1", 0o600).is_err());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_bare_file_name_is_in_the_current_folder() {
    use std::path::Path;
    assert_eq!(folder_of(Path::new("manifest.json")), Path::new("."));
    assert_eq!(folder_of(Path::new("out/manifest.json")), Path::new("out"));
    assert_eq!(folder_of(Path::new("/manifest.json")), Path::new("/"));
}

/// Root edits files in folders other users can write to: a link one of them leaves where a
/// temporary file or a copy goes must never lead the write to another file.
#[test]
fn a_link_left_in_the_folder_never_leads_a_write_elsewhere() {
    let dir = scratch("links");
    let victim = dir.join("victim");
    std::fs::write(&victim, "keep\n").unwrap();
    std::fs::set_permissions(&victim, std::fs::Permissions::from_mode(0o600)).unwrap();
    let path = dir.join("node.config");
    let untouched = |what: &str| {
        assert_eq!(
            std::fs::read_to_string(&victim).unwrap(),
            "keep\n",
            "{what}"
        );
        let mode = std::fs::metadata(&victim).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600, "{what}");
    };
    for planted in [
        ".node.config.tmp",
        "node.config.bak",
        ".node.config.bak.tmp",
        "node.config.tmp",
    ] {
        let _ = std::fs::remove_file(&path);
        std::fs::write(&path, "old\n").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        let _ = std::fs::remove_file(dir.join(planted));
        std::os::unix::fs::symlink(&victim, dir.join(planted)).unwrap();
        replace_atomically(&path, "old\n", "new\n").unwrap();
        untouched(planted);
        write_whole(&path, "whole\n", 0o644).unwrap();
        untouched(planted);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "whole\n");
        let copy = dir.join("node.config.bak");
        assert!(!copy.is_symlink(), "{planted}");
        assert_eq!(std::fs::read_to_string(copy).unwrap(), "old\n");
    }
    // The file itself is a link: refused, with both files as they were.
    std::fs::remove_file(&path).unwrap();
    std::os::unix::fs::symlink(&victim, &path).unwrap();
    let refused = replace_atomically(&path, "keep\n", "new\n").unwrap_err();
    assert_eq!(refused.kind(), ErrorKind::InvalidInput);
    untouched("the file");
    assert!(path.is_symlink());
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A folder under the temporary file's name cannot be removed as a file: that is the reason
/// given, not that the name is taken.
#[test]
fn why_the_temporary_name_could_not_be_freed_is_told() {
    let dir = scratch("folder-in-the-way");
    let path = dir.join("stamp");
    std::fs::create_dir(dir.join("stamp.tmp")).unwrap();
    let error = write_whole(&path, "1\n", 0o644).unwrap_err();
    assert_ne!(error.kind(), ErrorKind::AlreadyExists, "{error}");
    assert!(!path.exists());
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Between the reading and the writing (a whole download, in `update`) whoever owns the folder
/// puts a link to another one in its place: the file there is another, and is left as it is.
#[test]
fn a_folder_changed_for_a_link_after_the_reading_leads_no_write_elsewhere() {
    let dir = scratch("swapped");
    let (mine, etc) = (dir.join("secrets"), dir.join("etc"));
    for (folder, text) in [(&mine, "read\n"), (&etc, "root's\n")] {
        std::fs::create_dir(folder).unwrap();
        std::fs::write(folder.join("environment"), text).unwrap();
    }
    let path = mine.join("environment");
    let was = std::fs::read_to_string(&path).unwrap();
    std::fs::rename(&mine, dir.join("aside")).unwrap();
    std::os::unix::fs::symlink(&etc, &mine).unwrap();
    let refused = replace_atomically(&path, &was, "new\n").unwrap_err();
    assert_eq!(refused.kind(), ErrorKind::InvalidData);
    let left = std::fs::read_to_string(etc.join("environment")).unwrap();
    assert_eq!(left, "root's\n");
    assert_eq!(std::fs::read_dir(&etc).unwrap().count(), 1);
    std::fs::remove_dir_all(&dir).unwrap();
}
