use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};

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
    replace_atomically(&path, "new\n").unwrap();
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
    assert!(replace_atomically(&path, "x").is_err());
    assert!(!path.exists());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn only_root_gives_a_file_another_owner() {
    let dir = scratch("owner");
    let path = dir.join("f");
    std::fs::write(&path, "x").unwrap();
    let root_owned = std::fs::metadata("/").unwrap();
    let mine = std::fs::metadata(&path).unwrap();
    assert!(keep_owner(&path, &mine).is_ok());
    // Whether this may change owners depends on who runs the tests (and in which namespace):
    // either the owner changes, or the file keeps its own.
    let now = || std::fs::metadata(&path).unwrap();
    if keep_owner(&path, &root_owned).is_ok() {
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
fn each_system_error_names_what_the_operator_can_act_on() {
    use std::io::ErrorKind as K;
    assert_eq!(ReadError::from(K::NotFound), ReadError::NotFound);
    assert_eq!(
        ReadError::from(K::PermissionDenied),
        ReadError::PermissionDenied
    );
    assert_eq!(ReadError::from(K::InvalidData), ReadError::NotText);
    assert_eq!(ReadError::from(K::Interrupted), ReadError::Other);
    assert_eq!(
        WriteError::from(K::PermissionDenied),
        WriteError::PermissionDenied
    );
    assert_eq!(WriteError::from(K::StorageFull), WriteError::Other);
    assert_eq!(CreateError::from(K::AlreadyExists), CreateError::Exists);
    assert_eq!(
        CreateError::from(K::PermissionDenied),
        CreateError::Write(WriteError::PermissionDenied)
    );
    assert_eq!(
        CreateError::from(K::StorageFull),
        CreateError::Write(WriteError::Other)
    );
}

#[test]
fn a_bare_file_name_is_in_the_current_folder() {
    use std::path::Path;
    assert_eq!(folder_of(Path::new("manifest.json")), Path::new("."));
    assert_eq!(folder_of(Path::new("out/manifest.json")), Path::new("out"));
    assert_eq!(folder_of(Path::new("/manifest.json")), Path::new("/"));
}
