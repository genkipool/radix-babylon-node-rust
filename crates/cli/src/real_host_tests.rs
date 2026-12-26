#![allow(clippy::unwrap_used, reason = "test")]

use std::io::{BufRead as _, Write as _};
use std::os::unix::fs::PermissionsExt as _;

use super::*;

fn path(dir: &tempfile::TempDir, name: &str) -> String {
    dir.path().join(name).to_str().unwrap().to_owned()
}

#[test]
fn files_are_read_created_once_replaced_listed_and_their_mode_and_space_known() {
    let dir = tempfile::tempdir().unwrap();
    let file = path(&dir, "a");
    let h = RealHost;
    assert_eq!(h.read(&file), Err(ReadError::NotFound));
    h.create_new(&file, "one").unwrap();
    assert_eq!(h.create_new(&file, "two"), Err(CreateError::Exists));
    assert_eq!(h.read(&file).unwrap(), "one");
    assert_eq!(h.mode(&file), Some(0o600));
    assert_eq!(h.mode(&path(&dir, "none")), None);
    assert_eq!(h.replace(&file, "two", "x"), Err(WriteError::Changed));
    h.replace(&file, "one", "three").unwrap();
    assert_eq!(read_file(&file).unwrap(), "three");
    assert!(
        h.list(dir.path().to_str().unwrap())
            .contains(&"a".to_owned())
    );
    assert!(h.free_bytes(dir.path().to_str().unwrap()).unwrap() > 0);
    assert_eq!(h.free_bytes(&path(&dir, "none")), None);
    let missing = path(&dir, "none/b");
    assert_eq!(
        h.create_new(&missing, "x"),
        Err(CreateError::Write(WriteError::Other))
    );
    assert_eq!(h.replace(&missing, "", "x"), Err(WriteError::Other));
}

#[test]
fn programs_run_with_and_without_input() {
    let h = RealHost;
    assert_eq!(h.command("echo", &["hi"]).as_deref(), Some("hi\n"));
    assert_eq!(h.command("false", &[]), None);
    assert_eq!(h.command("/nonexistent/program", &[]), None);
    assert_eq!(h.command_input("cat", &[], "in").as_deref(), Some("in"));
    assert_eq!(h.command_input("false", &[], "in"), None);
    assert_eq!(h.command_input("/nonexistent/program", &[], "in"), None);
    assert!(h.interactive("true", &[]));
    assert!(!h.interactive("false", &[]));
}

#[test]
fn time_randomness_and_a_pause() {
    let h = RealHost;
    assert!(h.now_unix() > 1_700_000_000);
    let hex = h.random_hex(16).unwrap();
    assert_eq!(hex.len(), 32);
    assert!(hex.bytes().all(|b| b.is_ascii_hexdigit()));
    assert_ne!(h.random_hex(16).unwrap(), hex);
    h.pause(0);
}

#[test]
fn http_get_answers_the_body_or_nothing() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/x", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let (mut s, _) = listener.accept().unwrap();
        let mut head = String::new();
        let mut reader = std::io::BufReader::new(s.try_clone().unwrap());
        while reader.read_line(&mut head).unwrap() > 2 {
            head.clear();
        }
        s.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 4\r\nconnection: close\r\n\r\nbody")
            .unwrap();
    });
    assert_eq!(RealHost.get(&url).as_deref(), Some("body"));
    server.join().unwrap();
    // Nothing listens there any more.
    assert_eq!(RealHost.get(&url), None);
}

#[test]
fn the_socket_answers_one_line_or_says_why_not() {
    let dir = tempfile::tempdir().unwrap();
    let socket = path(&dir, "admin.sock");
    assert_eq!(RealHost.ask(&socket, "x"), Err(AskError::NotRunning));
    let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    let server = std::thread::spawn(move || {
        for answer in [&b"ok\n"[..], b"", b"\xff\n"] {
            let (mut s, _) = listener.accept().unwrap();
            let mut line = String::new();
            std::io::BufReader::new(s.try_clone().unwrap())
                .read_line(&mut line)
                .unwrap();
            assert_eq!(line, "ping\n");
            s.write_all(answer).unwrap();
        }
    });
    assert_eq!(RealHost.ask(&socket, "ping").as_deref(), Ok("ok"));
    // A closed connection without a line is no answer.
    assert_eq!(RealHost.ask(&socket, "ping"), Err(AskError::NoAnswer));
    // So is an answer that is not text.
    assert_eq!(RealHost.ask(&socket, "ping"), Err(AskError::NoAnswer));
    server.join().unwrap();
}

#[test]
fn what_the_user_may_not_touch_is_told_as_permission_denied() {
    if rustix::process::geteuid().is_root() {
        return; // root passes every permission check
    }
    let dir = tempfile::tempdir().unwrap();
    let locked = dir.path().join("locked");
    std::fs::create_dir(&locked).unwrap();
    let file = locked.join("f").to_str().unwrap().to_owned();
    let kept = locked.join("kept").to_str().unwrap().to_owned();
    std::fs::write(&kept, "old").unwrap();
    let socket = locked.join("s").to_str().unwrap().to_owned();
    let _listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o500)).unwrap();
    std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o000)).unwrap();
    let h = RealHost;
    assert_eq!(
        h.create_new(&file, "x"),
        Err(CreateError::Write(WriteError::PermissionDenied))
    );
    assert_eq!(
        h.replace(&kept, "old", "x"),
        Err(WriteError::PermissionDenied)
    );
    assert_eq!(h.ask(&socket, "x"), Err(AskError::PermissionDenied));
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o700)).unwrap();
}

#[test]
fn a_folder_is_open_to_its_owner_and_to_a_user_nobody_knows() {
    let dir = tempfile::tempdir().unwrap();
    let mine = std::fs::canonicalize(dir.path()).unwrap();
    let mine = mine.to_str().unwrap();
    let me = RealHost.command("id", &["-un"]).unwrap();
    // The first one of its owner's: the folder itself, or one above when that is its home.
    let open = RealHost.open_folder(me.trim(), mine);
    assert!(open.is_some_and(|o| mine.starts_with(&o)));
    let nobody = RealHost.open_folder("no-such-user-here", "/proc");
    assert_eq!(nobody.as_deref(), Some("/proc"));
}

/// What `init` puts in place is the program that runs: here, the one that holds these tests.
#[test]
fn the_program_that_runs_is_named_whole() {
    let own = RealHost.own_program().unwrap();
    assert!(own.starts_with('/'), "{own}");
    assert_eq!(
        std::fs::canonicalize(own).unwrap(),
        std::fs::canonicalize("/proc/self/exe").unwrap()
    );
}
