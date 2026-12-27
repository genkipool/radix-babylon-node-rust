use super::*;

/// `[index]` in `dir`, with the API at `bind`.
fn config(dir: &std::path::Path, bind: &str) -> Config {
    let text = format!(
        "schema_version = 1\nnetwork = \"stokenet\"\nnode_type = \"full\"\n[index]\nenabled = true\n\
         start = \"genesis\"\ndir = \"{}\"\napi_bind = \"{bind}\"\n",
        dir.join("index").display()
    );
    radixd_config::check(&text, Vec::new()).unwrap().config
}

/// Ticks until the index runs, or 10 s.
fn runs_in_time(index: &mut Index, catalog: &Catalog) -> bool {
    let until = Instant::now() + Duration::from_secs(10);
    while !matches!(index.state, State::Running(_)) && Instant::now() < until {
        index.tick(catalog);
        std::thread::sleep(Duration::from_millis(20));
    }
    matches!(index.state, State::Running(_))
}

#[test]
fn an_index_whose_address_is_taken_starts_once_it_is_free() {
    let dir = tempfile::tempdir().unwrap();
    let catalog = Catalog::new(radixd_i18n::Lang::En).unwrap();
    // An address of its own: once free, no other test that runs meanwhile takes the port.
    let taken = std::net::TcpListener::bind("127.83.29.7:0").unwrap();
    let bind = taken.local_addr().unwrap().to_string();
    let mut index = Index::start(&config(dir.path(), &bind), None, &catalog);
    std::thread::sleep(PAUSES.0 * 2);
    index.tick(&catalog);
    // Tried again and refused again: the pause grows up to the longest.
    let State::Waiting(_, mut pauses) = index.state else {
        panic!("not waiting");
    };
    assert_eq!(pauses.take(), PAUSES.1);
    drop(taken);
    assert!(runs_in_time(&mut index, &catalog));
    index.stop();
}

#[test]
fn an_index_whose_folder_does_not_open_or_whose_node_does_not_read_starts_once_they_do() {
    let dir = tempfile::tempdir().unwrap();
    let catalog = Catalog::new(radixd_i18n::Lang::Es).unwrap();
    let (folder, node) = (dir.path().join("index"), dir.path().join("node.config"));
    std::fs::write(&folder, "not a folder").unwrap();
    let config = config(dir.path(), "127.0.0.1:0");
    let mut index = Index::start(&config, Some(node.clone()), &catalog);
    assert!(matches!(index.state, State::Waiting(..)));
    std::fs::write(&node, "network.id=2\n").unwrap();
    std::thread::sleep(PAUSES.0 * 2);
    index.tick(&catalog);
    assert!(matches!(index.state, State::Waiting(..)));
    std::fs::remove_file(&folder).unwrap();
    assert!(runs_in_time(&mut index, &catalog));
}

/// Each reason reads in each language, with its values and the pause in place.
#[test]
fn each_reason_is_told_in_words() {
    let values = [
        ("dir", "/index/here"),
        ("bind", "127.0.0.1:1"),
        ("path", "/node.config"),
        ("reason", "busy"),
        ("minutes", "8"),
    ];
    for (id, holds) in [
        ("run-no-index-store", "/index/here"),
        ("run-no-index-api", "127.0.0.1:1"),
        ("run-no-index-node-config", "/node.config"),
    ] {
        for lang in radixd_i18n::Lang::ALL {
            let args = values.map(|(name, value)| (name, Arg::Text(value)));
            let text = Catalog::new(lang).unwrap().text(id, &args);
            for part in [holds, "busy", "8 min"] {
                assert!(text.contains(part), "{lang:?}: {part} not in {text}");
            }
        }
    }
}
