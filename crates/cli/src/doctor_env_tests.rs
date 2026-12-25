use radixd_i18n::Lang;

use super::*;
use crate::DEFAULT_CONFIG;
use crate::tests::{FakeHost, catalog};

const ENV: &str = "/srv/radixd/environment";

fn readers(mode: u32, group: Option<&str>, node: &[&str]) -> Readers {
    Readers {
        mode,
        group: group.map(str::to_owned),
        node_groups: node.iter().map(|g| (*g).to_owned()).collect(),
    }
}

/// The ids and arguments of what is found about a file with these readers.
fn found(r: &Readers) -> Vec<(&'static str, Vec<String>)> {
    environment_findings(ENV, "A=1\n", Some(r))
        .iter()
        .map(|f| {
            (
                f.id,
                f.args.iter().map(|(_, v)| v.as_str().to_owned()).collect(),
            )
        })
        .collect()
}

#[test]
fn only_root_the_node_s_user_and_its_groups_may_read_the_file() {
    for r in [
        readers(0o600, Some("users"), &[]),
        readers(0o640, Some("radixd"), &["radixd"]),
        readers(0o640, Some("node"), &["radixd", "node"]),
        readers(0o640, Some("root"), &[]),
    ] {
        assert_eq!(
            found(&r),
            [("doctor-env-private", vec![ENV.to_owned()])],
            "{r:?}"
        );
    }
    let one = |id, args: &[&str]| (id, args.iter().map(|a| (*a).to_owned()).collect());
    assert_eq!(
        found(&readers(0o644, Some("radixd"), &["radixd"])),
        [one("doctor-env-readable", &[ENV, "644"])]
    );
    assert_eq!(
        found(&readers(0o640, Some("users"), &["radixd", "node"])),
        [one("doctor-env-group", &[ENV, "users", "radixd"])]
    );
    assert_eq!(
        found(&readers(0o664, None, &[])),
        [
            one("doctor-env-readable", &[ENV, "664"]),
            one("doctor-env-group", &[ENV, "?", "root"])
        ]
    );
}

#[test]
fn a_password_in_the_file_is_a_warning() {
    let text = format!("A=1\n {KEYSTORE_PASSWORD_VAR}=x\n");
    let found = environment_findings(ENV, &text, None);
    let ids: Vec<_> = found.iter().map(|f| (f.level, f.id)).collect();
    assert_eq!(
        ids,
        [
            (Level::Ok, "doctor-env-private"),
            (Level::Warning, "doctor-password-in-env")
        ]
    );
}

#[test]
fn a_folder_of_the_node_s_user_that_holds_root_s_files_is_a_warning() {
    let h = FakeHost::new();
    let mut c = h.commands.borrow_mut();
    c.insert("stat -L -c %U /srv/radixd".into(), "radixd\n".into());
    c.insert("stat -L -c %U /etc/node".into(), "root\n".into());
    c.insert("stat -L -c %U /opt/ana".into(), "ana\n".into());
    c.insert("stat -L -c %U /opt/nodecli".into(), "radixd\n".into());
    drop(c);
    let of = |config, env| folder_findings(&[config, env], Some("radixd"), &h);
    let config = Some("/srv/radixd/node.config");
    let args = [("path", "/srv/radixd"), ("owner", "radixd")];
    let warned = [finding(Level::Warning, "doctor-folder-owner", &args)];
    assert_eq!(of(config, Some(ENV)), warned);
    assert_eq!(of(Some("/etc/node/node.config"), Some(ENV)), warned);
    assert_eq!(of(Some("/etc/node/node.config"), None), []);
    // The folder may be root's: the one above it is not.
    let above = finding(
        Level::Warning,
        "doctor-folder-above",
        &[("path", "/opt/nodecli"), ("owner", "radixd")],
    );
    assert_eq!(of(Some("/opt/nodecli/node/node.config"), None), [above]);
    // Another person's folder is no way in for the node's user.
    assert_eq!(of(Some("/opt/ana/node/node.config"), None), []);
    assert_eq!(of(Some("node.config"), Some("/environment")), []);
}

/// The quick start: `init`, then `doctor`, on the files `init` wrote with the permissions and
/// owner it gave them.
#[test]
fn doctor_finds_nothing_wrong_in_the_files_init_writes() {
    let mut h = FakeHost::new();
    h.commands_succeed = true;
    h.files
        .borrow_mut()
        .insert("/opt/node/bin/core".into(), Ok(String::new()));
    h.modes
        .borrow_mut()
        .insert("/opt/node/libcorerust.so".into(), 0o644);
    let en = catalog(Lang::En);
    let args = ["--network=stokenet", "--dist=/opt/node"];
    let made = crate::init_cmd::init("radix-cli", &args, &en, &h);
    assert_eq!(made.code, crate::exit::OK, "{made:?}");
    let ran = h.ran.borrow().clone();
    let given = |program: &str| {
        let found = ran.iter().find_map(|r| {
            let rest = r.strip_prefix(program)?.strip_suffix(ENV)?;
            Some(rest.trim().to_owned())
        });
        found.unwrap()
    };
    let bits = u32::from_str_radix(&given("chmod"), 8).unwrap();
    let owner = given("chown");
    let (_, group) = owner.split_once(':').unwrap();
    h.modes.borrow_mut().insert(ENV.into(), bits);
    let mut c = h.commands.borrow_mut();
    c.insert(format!("stat -c %G {ENV}"), format!("{group}\n"));
    c.insert(
        "systemctl show -p User --value radixd".into(),
        "radixd\n".into(),
    );
    c.insert("id -Gn radixd".into(), "radixd\n".into());
    drop(c);
    let readers = Readers::of(ENV, DEFAULT_CONFIG, &h).unwrap();
    assert_eq!(readers.mode, 0o640);
    let out = crate::doctor_cmd::doctor(false, None, Vec::new(), &en, &h);
    assert!(
        out.stdout.contains("Only root and the node can read"),
        "{out:?}"
    );
    assert!(!out.stdout.contains("may hold secrets"), "{out:?}");
}
