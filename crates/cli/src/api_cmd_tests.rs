use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt as _;

use radixd_i18n::Lang;

use super::*;
use crate::api_listen::*;
use crate::tests::{FakeHost, catalog};

const TOML: &str = "schema_version = 1\nnetwork = \"stokenet\"\nnode_type = \"full\"\n\
                    [java]\nconfig_file = \"/n.config\"\n";
const NODE: &str = "# node\napi.core.bind_address=127.0.0.1\napi.core.port=3333\n\
                    api.system.bind_address=127.0.0.1\nnetwork.p2p.listen_port=30000\n";

fn host(toml: &str, node: &str) -> FakeHost {
    let h = FakeHost::new();
    h.files
        .borrow_mut()
        .insert("/r.toml".into(), Ok(toml.into()));
    h.files
        .borrow_mut()
        .insert("/n.config".into(), Ok(node.into()));
    h
}

fn set(h: &FakeHost, words: &[&str]) -> Outcome {
    let mut all = words.to_vec();
    all.push("/r.toml");
    api_set(&all, Vec::new(), &catalog(Lang::En), h)
}

fn text(id: &str, args: &[(&str, Arg<'_>)]) -> String {
    catalog(Lang::En).text(id, args)
}

#[test]
fn listen_addresses_are_ips_with_a_port() {
    let l = |h: &str, p| Listen {
        host: h.into(),
        port: p,
    };
    assert_eq!(parse_listen("0.0.0.0:9000", 1), Some(l("0.0.0.0", 9000)));
    assert_eq!(parse_listen("192.0.2.4", 3333), Some(l("192.0.2.4", 3333)));
    assert_eq!(parse_listen("[::1]:80", 1), Some(l("::1", 80)));
    assert_eq!(parse_listen("::", 5), Some(l("::", 5)));
    assert_eq!(parse_listen("[::]", 5), Some(l("::", 5)));
    for bad in [
        "node.example:1",
        "localhost",
        "192.0.2.4:0",
        "192.0.2.4:99999",
        "",
    ] {
        assert_eq!(parse_listen(bad, 1), None, "{bad}");
    }
    assert_eq!(parse_listen("192.0.2.4", 0), None);
    assert_eq!(l("::", 5).address(), "[::]:5");
    assert_eq!(l("127.0.0.1", 5).address(), "127.0.0.1:5");
    assert!(l("localhost", 1).is_local() && l("::1", 1).is_local() && l("127.0.0.9", 1).is_local());
    assert!(l("[::1]", 1).is_local());
    assert!(!l("0.0.0.0", 1).is_local() && !l("::", 1).is_local() && !l("192.0.2.1", 1).is_local());
}

#[test]
fn a_node_api_left_unset_listens_on_the_node_s_defaults() {
    let at = |text: &str, api| read_properties(text).listen(api).unwrap().address();
    assert_eq!(at("api.system.bind_address=\n", "system"), "127.0.0.1:3334");
    assert_eq!(
        at(
            "api.prometheus.bind_address=::\napi.prometheus.port=x\n",
            "prometheus"
        ),
        "[::]:3335"
    );
}

#[test]
fn the_list_shows_every_api_and_warns_when_one_is_open() {
    let h = host(TOML, NODE);
    let out = api_list("/r.toml", Vec::new(), &catalog(Lang::En), &h);
    assert_eq!(out.code, exit::OK, "{}", out.stderr);
    let lines: Vec<&str> = out.stdout.lines().collect();
    assert_eq!(lines.len(), 5);
    assert!(lines[0].starts_with("core ") && lines[0].contains("127.0.0.1:3333"));
    assert!(lines[3].starts_with("engine_state ") && lines[3].contains("127.0.0.1:3336"));
    assert!(lines[4].starts_with("metrics (radixd) ") && lines[4].contains("127.0.0.1:3338"));
    assert!(lines.iter().all(|l| l.ends_with(&text("api-local", &[]))));
    let open = host(
        TOML,
        &NODE.replace(
            "api.core.bind_address=127.0.0.1",
            "api.core.bind_address=0.0.0.0",
        ),
    );
    let out = api_list("/r.toml", Vec::new(), &catalog(Lang::En), &open);
    assert_eq!(out.code, exit::WARNING);
    assert!(
        out.stdout
            .lines()
            .next()
            .unwrap()
            .ends_with(&text("api-open", &[]))
    );
}

#[test]
fn without_the_node_s_config_nothing_is_listed_or_changed() {
    let no_path = host(
        "schema_version = 1\nnetwork = \"stokenet\"\nnode_type = \"full\"\n",
        NODE,
    );
    let out = api_list("/r.toml", Vec::new(), &catalog(Lang::En), &no_path);
    assert_eq!(
        (out.code, out.stderr),
        (exit::CRITICAL, line(text("api-no-node-config", &[])))
    );
    let empty = host(&TOML.replace("\"/n.config\"", "\"\""), NODE);
    let out = api_list("/r.toml", Vec::new(), &catalog(Lang::En), &empty);
    assert_eq!(
        (out.code, out.stderr),
        (exit::CRITICAL, line(text("api-no-node-config", &[])))
    );
    let missing = host(&TOML.replace("/n.config", "/gone"), NODE);
    let out = set(&missing, &["core", "127.0.0.1:4000"]);
    assert_eq!(out.code, exit::CRITICAL);
    assert!(out.stderr.contains("/gone"));
    let bad_toml = api_list("/nothing.toml", Vec::new(), &catalog(Lang::En), &no_path);
    assert_eq!(bad_toml.code, exit::CRITICAL);
    let bad_set = set(&FakeHost::new(), &["core", "127.0.0.1:4000"]);
    assert_eq!(bad_set.code, exit::CRITICAL);
}

#[test]
fn bad_requests_change_nothing() {
    let h = host(TOML, NODE);
    let cases: [(&[&str], &str); 4] = [
        (&["core"], "api-set-usage"),
        (&["mesh", "127.0.0.1"], "api-unknown"),
        (&["core", "node.example"], "api-bad-address"),
        (&["metrics", "node.example"], "api-bad-address"),
    ];
    for (words, id) in cases {
        let out = if words.len() == 1 {
            api_set(words, Vec::new(), &catalog(Lang::En), &h)
        } else {
            set(&h, words)
        };
        assert_eq!(out.code, exit::USAGE, "{words:?}");
        let first = out.stderr.lines().next().unwrap();
        let expected = text(
            id,
            &[
                ("api", Arg::Text(words[0])),
                (
                    "address",
                    Arg::Text(words.get(1).copied().unwrap_or_default()),
                ),
            ],
        );
        assert_eq!(first, expected);
    }
    let out = set(&h, &["core", "127.0.0.1:30000"]);
    assert_eq!(
        out.stderr,
        line(text(
            "api-port-taken",
            &[("port", Arg::Count(30000)), ("owner", Arg::Text("p2p"))]
        ))
    );
    let out = set(&h, &["metrics", "127.0.0.1:3334"]);
    assert!(out.stderr.contains("system"));
    let out = set(&h, &["metrics", "0.0.0.0:3338"]);
    assert_eq!(out.stderr, line(text("api-metrics-local-only", &[])));
    assert_eq!(h.get("/n.config"), NODE);
    assert_eq!(h.get("/r.toml"), TOML);
}

#[test]
fn the_same_address_again_is_not_a_change() {
    let h = host(TOML, NODE);
    let out = set(&h, &["core", "127.0.0.1"]);
    assert_eq!(out.code, exit::OK);
    assert!(out.stdout.contains("already listens on 127.0.0.1:3333"));
    assert_eq!(h.get("/n.config"), NODE);
}

#[test]
fn opening_a_node_api_needs_yes_and_says_what_it_exposes() {
    let h = host(TOML, NODE);
    let out = set(&h, &["core", "0.0.0.0"]);
    assert_eq!(out.code, exit::USAGE);
    assert!(out.stderr.contains(&text("api-exposes-core", &[])));
    assert_eq!(h.get("/n.config"), NODE);
    let twice = set(&h, &["--yes", "--yes", "core", "0.0.0.0"]);
    assert_eq!(twice.code, exit::USAGE);
    assert_eq!(h.get("/n.config"), NODE);
    let out = set(&h, &["--yes", "core", "0.0.0.0"]);
    assert_eq!(out.code, exit::WARNING, "{}", out.stderr);
    assert!(out.stdout.contains("will listen on 0.0.0.0:3333"));
    assert!(out.stdout.contains(&text("api-exposes-core", &[])));
    assert!(
        h.get("/n.config")
            .contains("\napi.core.bind_address=0.0.0.0\napi.core.port=3333\n")
    );
    assert!(h.get("/n.config").starts_with("# node\n"));
}

#[test]
fn a_local_move_is_written_without_asking() {
    let h = host(TOML, NODE);
    let out = set(&h, &["engine_state", "127.0.0.1:4336"]);
    assert_eq!(out.code, exit::OK, "{}", out.stderr);
    let node = h.get("/n.config");
    assert!(
        node.ends_with("api.engine_state.bind_address=127.0.0.1\napi.engine_state.port=4336\n")
    );
    assert_eq!(h.get("/r.toml"), TOML);
}

#[test]
fn radixd_follows_the_system_api_unless_its_health_url_was_chosen() {
    let h = host(TOML, NODE);
    let out = set(&h, &["system", "127.0.0.1:4334"]);
    assert_eq!(out.code, exit::OK, "{}", out.stderr);
    assert!(out.stdout.contains("http://127.0.0.1:4334/system/health"));
    assert!(
        h.get("/r.toml")
            .contains("health_url = \"http://127.0.0.1:4334/system/health\"")
    );
    let chosen = format!("{TOML}health_url = \"http://192.0.2.9:1/system/health\"\n");
    let h = host(&chosen, NODE);
    let out = set(&h, &["system", "127.0.0.1:4334"]);
    assert_eq!(out.code, exit::OK);
    assert_eq!(h.get("/r.toml"), chosen);
    // Every address on the machine: radixd keeps probing on loopback, nothing to follow.
    let h = host(TOML, NODE);
    let out = set(&h, &["system", "0.0.0.0", "--yes"]);
    assert_eq!(out.code, exit::WARNING);
    assert_eq!(h.get("/r.toml"), TOML);
}

#[test]
fn the_metrics_move_on_this_machine() {
    let h = host(TOML, NODE);
    let out = set(&h, &["metrics", "[::1]:9338"]);
    assert_eq!(out.code, exit::OK, "{}", out.stderr);
    assert!(out.stdout.contains("/r.toml"));
    assert!(h.get("/r.toml").contains("bind = \"[::1]:9338\""));
    assert_eq!(h.get("/n.config"), NODE);
}

#[test]
fn metrics_moved_without_a_port_keep_their_own_port() {
    let toml = format!("{TOML}[metrics]\nbind = \"127.0.0.1:9338\"\n");
    let h = host(&toml, NODE);
    let out = set(&h, &["metrics", "[::1]"]);
    assert_eq!(out.code, exit::OK, "{}", out.stderr);
    assert!(
        h.get("/r.toml").contains("bind = \"[::1]:9338\""),
        "{}",
        h.get("/r.toml")
    );
}

#[test]
fn a_failed_write_is_reported() {
    let mut h = host(TOML, NODE);
    h.fail_writes = true;
    assert_eq!(set(&h, &["core", "127.0.0.1:4333"]).code, exit::CRITICAL);
    assert_eq!(set(&h, &["metrics", "127.0.0.1:4338"]).code, exit::CRITICAL);
}

#[test]
fn a_section_written_inline_is_refused_and_left_as_it_was() {
    // `[metrics]` written as an inline table is valid TOML that radixd reads, but a key cannot be
    // added to it without rewriting the operator's line: the change is refused, nothing written.
    let toml = TOML.replace("[java]", "metrics = { bind = \"127.0.0.1:9338\" }\n[java]");
    let h = host(&toml, NODE);
    let out = set(&h, &["metrics", "127.0.0.1:4338"]);
    assert_eq!(out.code, exit::CRITICAL, "{}", out.stdout);
    let refused = text("api-config-refused", &[("path", Arg::Text("/r.toml"))]);
    assert!(out.stderr.contains(&refused), "{}", out.stderr);
    assert_eq!(h.get("/r.toml"), toml);
}

#[test]
fn a_variable_that_is_not_text_stops_api_set() {
    let h = host(TOML, NODE);
    let vars = vec![(OsString::from("RADIXD_X"), OsString::from_vec(vec![0xff]))];
    let out = api_set(
        &["core", "127.0.0.1", "/r.toml"],
        vars,
        &catalog(Lang::En),
        &h,
    );
    assert_eq!(out.code, exit::CRITICAL);
}

#[test]
fn the_command_line_reaches_api() {
    let h = host(TOML, NODE);
    let run = |words: &[&str]| {
        let argv = std::iter::once("radix-cli")
            .chain(words.iter().copied())
            .map(OsString::from)
            .collect();
        crate::run(argv, Vec::new(), &catalog(Lang::En), &h)
    };
    assert_eq!(run(&["api", "/r.toml"]).code, exit::OK);
    assert_eq!(run(&["api", "set"]).code, exit::USAGE);
    assert_eq!(run(&["api"]).code, exit::CRITICAL);
}
