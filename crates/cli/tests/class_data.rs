//! `radixd run` with `[java] class_data_archive`: made on the first run, used on the next, made
//! again when a jar changes, and never used from a directory others can write.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "test helpers outside #[test] functions: a failure there is the test failing"
)]

use std::io::Read as _;
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};

mod common;

/// A dist whose `bin/core` records `JAVA_OPTS` and, like the JVM, writes the archive it is asked
/// to make; and a JVM directory with the two files the fingerprint reads.
fn setup(dir: &Path) {
    for d in ["dist/bin", "dist/lib", "jvm/bin", "jvm/lib"] {
        std::fs::create_dir_all(dir.join(d)).unwrap();
    }
    std::fs::write(dir.join("dist/lib/core.jar"), "v1").unwrap();
    std::fs::write(dir.join("jvm/bin/java"), "").unwrap();
    std::fs::write(dir.join("jvm/lib/modules"), "").unwrap();
    common::fake_core(
        &dir.join("dist"),
        &format!(
            "echo \"$JAVA_OPTS\" >> {log}\n\
             case \"$JAVA_OPTS\" in *ArchiveClassesAtExit=*) \
             a=${{JAVA_OPTS#*ArchiveClassesAtExit=}}; echo cds > \"${{a%% *}}\";; esac\nexec sleep 30",
            log = dir.join("starts").display()
        ),
    );
    std::fs::write(
        dir.join("environment"),
        format!(
            "JAVA_HOME={}\nJAVA_OPTS=\"-Xmx1g\"\n",
            dir.join("jvm").display()
        ),
    )
    .unwrap();
    std::fs::write(
        dir.join("radixd.toml"),
        format!(
            "schema_version = 1\nnetwork = \"localnet\"\nnode_type = \"full\"\n[java]\n\
             dist_dir = \"{d}/dist\"\nconfig_file = \"{d}/node.config\"\n\
             environment_file = \"{d}/environment\"\n\
             health_url = \"http://127.0.0.1:9/system/health\"\nstop_grace_seconds = 2\n\
             class_data_archive = \"{d}/cds/classes.jsa\"\n[admin]\nsocket = \"{d}/admin.sock\"\n",
            d = dir.display()
        ),
    )
    .unwrap();
}

/// One run: start, give the node a moment, stop; what radixd said and what the node got.
fn run_once(dir: &Path) -> (String, String) {
    let starts = dir.join("starts");
    // Before radixd runs: the node may start sooner than this thread goes on.
    let before = std::fs::read_to_string(&starts).unwrap_or_default().len();
    let mut child = common::run(&dir.join("radixd.toml"), Stdio::piped());
    let deadline = Instant::now() + Duration::from_secs(10);
    while std::fs::read_to_string(&starts).unwrap_or_default().len() == before {
        if Instant::now() >= deadline {
            child.kill().unwrap();
            let said = child.wait_with_output().unwrap().stderr;
            let said = String::from_utf8_lossy(&said);
            panic!("the node did not start: {said}");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let pid = rustix::process::Pid::from_child(&child);
    rustix::process::kill_process(pid, rustix::process::Signal::TERM).unwrap();
    child.wait().unwrap();
    let mut err = String::new();
    child
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut err)
        .unwrap();
    let opts = std::fs::read_to_string(&starts).unwrap()[before..].to_owned();
    (err, opts)
}

#[test]
fn the_archive_is_made_then_used_then_made_again_when_a_jar_changes() {
    let dir = tempfile::tempdir().unwrap();
    setup(dir.path());
    let archive = dir.path().join("cds/classes.jsa");

    let (err, opts) = run_once(dir.path());
    assert!(err.contains("will write the class data archive"), "{err}");
    assert_eq!(
        opts.trim(),
        format!(
            "-XX:ArchiveClassesAtExit={} -Xlog:cds*=error -Xmx1g",
            archive.display()
        )
    );
    let cds = std::fs::metadata(dir.path().join("cds")).unwrap();
    assert_eq!(cds.permissions().mode() & 0o777, 0o700);

    let (err, opts) = run_once(dir.path());
    assert!(
        err.contains("Starting the node with the class data archive"),
        "{err}"
    );
    assert_eq!(
        opts.trim(),
        format!("-XX:SharedArchiveFile={} -Xmx1g", archive.display())
    );

    std::fs::write(dir.path().join("dist/lib/core.jar"), "v2, longer").unwrap();
    let (_, opts) = run_once(dir.path());
    assert!(opts.contains("-XX:ArchiveClassesAtExit="), "{opts}");
}

#[test]
fn an_archive_others_can_write_is_not_used() {
    let dir = tempfile::tempdir().unwrap();
    setup(dir.path());
    let cds = dir.path().join("cds");
    std::fs::create_dir(&cds).unwrap();
    std::fs::set_permissions(&cds, std::fs::Permissions::from_mode(0o777)).unwrap();
    let (err, opts) = run_once(dir.path());
    assert!(err.contains("is not used"), "{err}");
    assert_eq!(opts.trim(), "-Xmx1g");
}

/// The stamp cannot be written (a folder has its name): the node starts as without an archive.
#[test]
fn an_archive_whose_stamp_cannot_be_written_is_not_made() {
    let dir = tempfile::tempdir().unwrap();
    setup(dir.path());
    let cds = dir.path().join("cds");
    std::fs::create_dir_all(cds.join("classes.jsa.stamp/taken")).unwrap();
    for made in [cds.join("classes.jsa.stamp"), cds] {
        std::fs::set_permissions(&made, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let (err, opts) = run_once(dir.path());
    assert!(err.contains("is not used"), "{err}");
    assert_eq!(opts.trim(), "-Xmx1g");
}
