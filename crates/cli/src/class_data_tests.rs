use super::*;

fn id(path: &str, size: u64, modified: i64) -> FileId {
    FileId {
        path: path.to_owned(),
        size,
        modified,
    }
}

fn state(stamp: Option<&str>, archive_after_stamp: bool, private: bool) -> ArchiveState {
    ArchiveState {
        stamp: stamp.map(str::to_owned),
        archive_after_stamp,
        private,
    }
}

#[test]
fn the_fingerprint_names_the_jvm_its_library_and_every_jar() {
    let f = fingerprint(
        &id("/jvm/bin/java", 10, 1),
        &id("/jvm/lib/modules", 20, 2),
        &[id("/d/lib/a.jar", 30, 3), id("/d/lib/b.jar", 40, 4)],
    );
    assert_eq!(
        f,
        "radixd-class-data-v1\n10 1 /jvm/bin/java\n20 2 /jvm/lib/modules\n\
         30 3 /d/lib/a.jar\n40 4 /d/lib/b.jar\n"
    );
    let changed = fingerprint(
        &id("/jvm/bin/java", 10, 1),
        &id("/jvm/lib/modules", 20, 2),
        &[id("/d/lib/a.jar", 31, 3), id("/d/lib/b.jar", 40, 4)],
    );
    assert_ne!(f, changed);
}

#[test]
fn a_matching_archive_is_used_and_anything_else_is_made_again() {
    let a = "/var/lib/radixd/classes.jsa";
    assert_eq!(
        decide(a, Some("f"), &state(Some("f"), true, true)),
        ClassData::Use
    );
    // A jar or the JVM changed.
    assert_eq!(
        decide(a, Some("g"), &state(Some("f"), true, true)),
        ClassData::Make
    );
    // The last run did not write the archive (it crashed, or was killed).
    assert_eq!(
        decide(a, Some("f"), &state(Some("f"), false, true)),
        ClassData::Make
    );
    // First run.
    assert_eq!(
        decide(a, Some("f"), &state(None, false, true)),
        ClassData::Make
    );
}

#[test]
fn nothing_is_made_or_used_when_it_cannot_be_done_safely() {
    let ok = state(Some("f"), true, true);
    assert_eq!(decide("/a.jsa", None, &ok), ClassData::Off);
    assert_eq!(decide("", Some("f"), &ok), ClassData::Off);
    assert_eq!(decide("/my dir/a.jsa", Some("f"), &ok), ClassData::Off);
    assert_eq!(
        decide("/a.jsa", Some("f"), &state(Some("f"), true, false)),
        ClassData::Off
    );
}

#[test]
fn each_decision_has_its_jvm_option() {
    assert_eq!(jvm_option(ClassData::Off, "/a.jsa"), None);
    assert_eq!(
        jvm_option(ClassData::Use, "/a.jsa").as_deref(),
        Some("-XX:SharedArchiveFile=/a.jsa")
    );
    assert_eq!(
        jvm_option(ClassData::Make, "/a.jsa").as_deref(),
        Some("-XX:ArchiveClassesAtExit=/a.jsa -Xlog:cds*=error")
    );
}

#[test]
fn the_option_goes_first_in_java_opts_and_keeps_the_operator_s_options() {
    let mut env = vec![
        ("A".to_owned(), "1".to_owned()),
        ("JAVA_OPTS".to_owned(), "-Xmx2g".to_owned()),
    ];
    add_jvm_option(&mut env, Some("-Xmx9g"), "-X:o");
    assert_eq!(env[1], ("JAVA_OPTS".to_owned(), "-X:o -Xmx2g".to_owned()));

    let mut inherited = Vec::new();
    add_jvm_option(&mut inherited, Some("-Xmx9g"), "-X:o");
    assert_eq!(
        inherited,
        [("JAVA_OPTS".to_owned(), "-X:o -Xmx9g".to_owned())]
    );

    for none in [None, Some("")] {
        let mut empty = Vec::new();
        add_jvm_option(&mut empty, none, "-X:o");
        assert_eq!(empty, [("JAVA_OPTS".to_owned(), "-X:o".to_owned())]);
    }
}
