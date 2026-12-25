use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _, symlink};

use super::*;

fn reads(folder: &Folder) -> String {
    let file = folder.file(OsStr::new("f"), OFlags::RDONLY, 0).unwrap();
    std::io::read_to_string(file).unwrap()
}

fn kind(result: Result<Folder>) -> Option<ErrorKind> {
    result.err().map(|e| e.kind())
}

/// `real/f`, and links to `real`: absolute, relative, through another one and through `..`.
fn tree() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let at = |name: &str| dir.path().join(name);
    std::fs::create_dir(at("real")).unwrap();
    std::fs::write(at("real/f"), "here").unwrap();
    symlink(at("real"), at("absolute")).unwrap();
    symlink("real", at("relative")).unwrap();
    symlink("absolute", at("twice")).unwrap();
    symlink("real/../real", at("up")).unwrap();
    symlink("loop", at("loop")).unwrap();
    dir
}

#[test]
fn links_of_root_s_or_one_s_own_are_followed() {
    let dir = tree();
    for name in ["real", "absolute", "relative", "twice", "up", "./real/."] {
        let folder = Folder::open(&dir.path().join(name)).unwrap();
        assert_eq!(reads(&folder), "here", "{name}");
    }
}

#[test]
fn a_link_another_user_made_is_refused_wherever_it_is() {
    let dir = tree();
    std::fs::create_dir(dir.path().join("real/in")).unwrap();
    let nobody = |_| false;
    for name in ["absolute", "relative", "twice", "up", "relative/in"] {
        let path = dir.path().join(name);
        let refused = kind(Folder::open_trusting(&path, &nobody));
        assert_eq!(refused, Some(ErrorKind::InvalidInput), "{name}");
    }
    assert_eq!(
        kind(Folder::open_trusting(&dir.path().join("real"), &nobody)),
        None
    );
}

#[test]
fn what_leads_nowhere_is_an_error() {
    let dir = tree();
    let at = |name: &str| kind(Folder::open(&dir.path().join(name)));
    assert_eq!(at("loop"), Some(ErrorKind::InvalidInput));
    assert_eq!(at("gone"), Some(ErrorKind::NotFound));
    assert_eq!(at("real/f"), Some(ErrorKind::NotADirectory));
}

/// What the folder was called when it was opened no longer matters.
#[test]
fn an_open_folder_stays_the_same_when_its_name_leads_elsewhere() {
    let dir = tree();
    let at = |name: &str| dir.path().join(name);
    let folder = Folder::open(&at("real")).unwrap();
    std::fs::rename(at("real"), at("moved")).unwrap();
    std::fs::create_dir(at("real")).unwrap();
    std::fs::write(at("real/f"), "elsewhere").unwrap();
    assert_eq!(reads(&folder), "here");
    folder.rename(OsStr::new("f"), OsStr::new("g")).unwrap();
    assert!(at("moved/g").exists());
    folder.remove(OsStr::new("g")).unwrap();
    folder.sync().unwrap();
    assert!(!at("moved/g").exists());
    assert_eq!(std::fs::read_to_string(at("real/f")).unwrap(), "elsewhere");
}

#[test]
fn only_root_s_links_and_one_s_own_are_trusted() {
    assert!(trusted(0, 1000) && trusted(1000, 1000));
    assert!(!trusted(1001, 1000) && !trusted(1000, 0));
}

/// As many links as the kernel follows, and not one more.
#[test]
fn a_path_of_too_many_links_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let at = |n: u32| dir.path().join(n.to_string());
    std::fs::create_dir(at(0)).unwrap();
    for n in 1..=MOST_LINKS + 1 {
        symlink(at(n - 1), at(n)).unwrap();
    }
    assert_eq!(kind(Folder::open(&at(MOST_LINKS))), None);
    let refused = kind(Folder::open(&at(MOST_LINKS + 1)));
    assert_eq!(refused, Some(ErrorKind::InvalidInput));
}

/// A tree with these permissions, asked about for a user that owns nothing in it.
#[test]
fn a_folder_its_group_or_anybody_can_write_in_is_open() {
    let dir = tree();
    let top = std::fs::canonicalize(dir.path()).unwrap();
    let at = |name: &str| top.join(name);
    std::fs::create_dir(at("real/in")).unwrap();
    let mode = |name: &str, bits: u32| {
        std::fs::set_permissions(at(name), std::fs::Permissions::from_mode(bits)).unwrap();
    };
    let another = std::fs::metadata(&top).unwrap().uid() + 1;
    let asked = |name: &str| first_open_folder(another, &at(name));
    for (above, itself, open) in [
        (0o755, 0o750, None),
        (0o775, 0o750, Some("real")),
        (0o757, 0o750, Some("real")),
        (0o1777, 0o750, None),
        (0o755, 0o1770, Some("real/in")),
        (0o755, 0o702, Some("real/in")),
    ] {
        mode("real", above);
        mode("real/in", itself);
        let open = open.map(&at);
        assert_eq!(asked("real/in"), open, "{above:o} {itself:o}");
        assert_eq!(asked("twice/in"), open, "through links");
    }
    mode("real/in", 0o750);
    assert_eq!(asked("real/not/yet"), None);
    // Anybody can make what is missing from a shared folder, and not what is there.
    mode("real", 0o1777);
    assert_eq!(asked("real/not/yet"), Some(at("real")));
    assert_eq!(asked("real/in/not"), None);
    mode("real", 0o755);
    assert_eq!(asked("loop"), Some(at("loop")));
    assert_eq!(asked("real/f/x"), Some(at("real/f/x")));
    let relative = Path::new("real");
    assert_eq!(first_open_folder(another, relative), Some(relative.into()));
}

/// Owning is enough whatever the permissions, of a folder or of a link in root's or anybody's.
#[test]
fn what_that_user_owns_is_open() {
    let dir = tempfile::tempdir().unwrap();
    let mine = std::fs::canonicalize(dir.path()).unwrap();
    std::fs::set_permissions(&mine, std::fs::Permissions::from_mode(0o500)).unwrap();
    let me = std::fs::metadata(&mine).unwrap().uid();
    let open = first_open_folder(me, &mine.join("not/yet"));
    assert!(open.is_some_and(|o| mine.starts_with(o)));
    let shm = Path::new("/dev/shm");
    let bits = std::fs::metadata(shm).map_or(0, |m| m.permissions().mode());
    if bits & 0o1002 == 0o1002 && std::fs::metadata(shm).unwrap().uid() != me {
        let link = shm.join(format!("radixd-link-{}", std::process::id()));
        let _ = std::fs::remove_file(&link);
        symlink("/proc", &link).unwrap();
        let asked = first_open_folder(me, &link.join("sys"));
        std::fs::remove_file(&link).unwrap();
        assert_eq!(asked, Some(link));
    }
}
