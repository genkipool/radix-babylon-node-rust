//! The crossing against a plain search of every version, and what each filter looks for.

use std::collections::{BTreeMap, BTreeSet};

use radix_common::types::NodeId;
use radixd_index_store::{Marker, Store, Table, VaultEvent, marker_key};
use radixd_testdata::fuzz::Rng;
use serde_json::json;

use super::{Found, Search, Span, cursor_of, cursor_version, find_page};

/// The versions the random tables mark.
const TOP: u64 = 40;

fn store_of(marked: &BTreeMap<u64, BTreeSet<Marker>>) -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let rows: Vec<_> = marked
        .iter()
        .flat_map(|(version, markers)| markers.iter().map(|m| marker_key(*m, *version)))
        .map(|key| (Table::TxMarker, key, Vec::new()))
        .collect();
    store.seed(&rows).unwrap();
    (dir, store)
}

#[test]
fn a_page_is_what_a_search_of_every_version_finds() {
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    // A marker without operands, neighbours in the table and a class.
    let markers = [
        Marker::User,
        Marker::Affected([1; 30]),
        Marker::Affected([2; 30]),
        Marker::Emitter([1; 30]),
        Marker::Class(1),
    ];
    for _ in 0..40 {
        let mut marked: BTreeMap<u64, BTreeSet<Marker>> = BTreeMap::new();
        for marker in markers {
            let one_in = 1 + rng.next_u64() % 5;
            for version in 1..=TOP {
                if rng.next_u64().is_multiple_of(one_in) {
                    marked.entry(version).or_default().insert(marker);
                }
            }
        }
        let (_dir, store) = store_of(&marked);
        for _ in 0..40 {
            let mut some = |most: u64| -> Vec<Marker> {
                (0..rng.next_u64() % (most + 1))
                    .map(|_| rng.pick(&markers))
                    .collect()
            };
            let all = [some(2), some(2), some(2)];
            let none = some(1);
            let search = Search {
                all: all.into_iter().filter(|g| !g.is_empty()).collect(),
                none,
            };
            let span = Span {
                from: 1 + rng.next_u64() % TOP,
                to: rng.next_u64() % (TOP + 3),
                ascending: rng.next_u64().is_multiple_of(2),
                limit: usize::try_from(1 + rng.next_u64() % 9).unwrap(),
            };
            let nothing = BTreeSet::new();
            let mut wanted: Vec<u64> = (span.from..=span.to)
                .filter(|v| {
                    let has = marked.get(v).unwrap_or(&nothing);
                    search.all.iter().all(|g| g.iter().any(|m| has.contains(m)))
                        && !search.none.iter().any(|m| has.contains(m))
                })
                .collect();
            if !span.ascending {
                wanted.reverse();
            }
            let next = wanted.get(span.limit).copied();
            wanted.truncate(span.limit);
            let found = find_page(&store, &search, span, u64::MAX).unwrap();
            let expected = Found {
                versions: wanted,
                next,
            };
            assert_eq!(found, expected, "{search:?} {span:?}");
        }
    }
}

#[test]
fn a_search_that_reads_too_much_stops_and_says_where_to_go_on() {
    // Two lists that never meet.
    let marked = (1..=TOP)
        .map(|v| {
            let of = if v % 2 == 0 {
                Marker::User
            } else {
                Marker::Failed
            };
            (v, BTreeSet::from([of]))
        })
        .collect();
    let (_dir, store) = store_of(&marked);
    let search = Search {
        all: vec![vec![Marker::User], vec![Marker::Failed]],
        none: Vec::new(),
    };
    let span = Span {
        from: 1,
        to: TOP,
        ascending: false,
        limit: 5,
    };
    assert_eq!(
        find_page(&store, &search, span, 200).unwrap(),
        Found::default()
    );
    // Pages of nothing that still go on, each from where the last one stopped.
    let mut to = TOP;
    let mut pages = 0;
    while let Some(next) = find_page(&store, &search, Span { to, ..span }, 10)
        .unwrap()
        .next
    {
        assert!(next < to, "{next} is not past {to}");
        to = next;
        pages += 1;
    }
    assert!(pages > 2, "{pages}");
}

#[test]
fn a_search_that_only_leaves_out_stops_too() {
    let marked = (1..=TOP)
        .map(|v| (v, BTreeSet::from([Marker::User])))
        .collect();
    let (_dir, store) = store_of(&marked);
    let search = Search {
        all: Vec::new(),
        none: vec![Marker::User],
    };
    let span = Span {
        from: 1,
        to: TOP,
        ascending: true,
        limit: 5,
    };
    let stopped = Found {
        versions: Vec::new(),
        next: Some(11),
    };
    assert_eq!(find_page(&store, &search, span, 10).unwrap(), stopped);
}

fn search_of(request: serde_json::Value) -> Option<Search> {
    let known = |address: &str| {
        let byte = address.parse::<u8>().ok();
        Ok::<_, ()>(byte.map(|b| NodeId([b; 30])))
    };
    Search::of(&request, known).unwrap()
}

#[test]
fn users_are_looked_for_unless_a_filter_or_a_kind_says_otherwise() {
    let user = vec![Marker::User];
    let call = Marker::OwnerCall([4; 30]);
    for (request, all, none) in [
        (json!({}), vec![user.clone()], vec![]),
        (json!({"kind_filter": 1}), vec![user.clone()], vec![]),
        (
            json!({"kind_filter": 2}),
            vec![vec![Marker::EpochChange]],
            vec![],
        ),
        (json!({"kind_filter": 3}), vec![], vec![]),
        (
            json!({"affected_global_entities_filter": ["4"]}),
            vec![vec![Marker::Affected([4; 30])], user.clone()],
            vec![],
        ),
        (
            json!({"accounts_with_manifest_owner_method_calls": ["4"]}),
            vec![vec![call]],
            vec![],
        ),
        (
            json!({"accounts_without_manifest_owner_method_calls": ["4"]}),
            vec![user.clone()],
            vec![call],
        ),
        (
            json!({"accounts_without_manifest_owner_method_calls": ["4"], "kind_filter": 3}),
            vec![vec![Marker::User, Marker::EpochChange, Marker::System]],
            vec![call],
        ),
        (
            json!({"transaction_status_filter": 1, "kind_filter": 3}),
            vec![],
            vec![Marker::Failed],
        ),
        (
            json!({"transaction_status_filter": 2}),
            vec![user, vec![Marker::Failed]],
            vec![],
        ),
        (
            json!({"events_filter": [
                {"event": "Deposit", "emitter_address": "4"},
                {"event": "Withdrawal", "resource_address": "5"},
            ]}),
            vec![
                vec![Marker::VaultEvent {
                    event: VaultEvent::Deposit,
                    emitter: Some([4; 30]),
                    resource: None,
                }],
                vec![Marker::VaultEvent {
                    event: VaultEvent::Withdrawal,
                    emitter: None,
                    resource: Some([5; 30]),
                }],
            ],
            vec![],
        ),
        (
            json!({"manifest_class_filter": {"class": "PoolContribution", "match_only_most_specific": true}}),
            vec![vec![Marker::MostSpecificClass(5)]],
            vec![],
        ),
    ] {
        assert_eq!(
            search_of(request.clone()),
            Some(Search { all, none }),
            "{request}"
        );
    }
    for field in [
        "manifest_resources_filter",
        "accounts_without_manifest_owner_method_calls",
    ] {
        assert_eq!(search_of(json!({ field: ["unknown"] })), None);
    }
    let unknown = json!({"events_filter": [{"event": "Deposit", "emitter_address": "unknown"}]});
    assert_eq!(search_of(unknown), None);
}

#[test]
fn a_cursor_is_read_as_the_gateway_reads_it() {
    let text = |json: &str| crate::paging::cursor_text(json.as_bytes());
    assert_eq!(cursor_of(21), text("{\"v\":21}"));
    for (json, version) in [
        ("{\"v\":21}", Some(21)),
        ("{\"v\":-1}", Some(-1)),
        ("{\"v\":\"5\"}", Some(5)),
        ("{\"v\":5.5}", Some(6)),
        ("{\"v\":4.5}", Some(4)),
        ("{\"v\":null}", None),
        ("{\"V\":5}", Some(5)),
        ("{\"v\":true}", Some(1)),
        ("{\"v\":\"5.5\"}", None),
        ("{\"v\":1e30}", None),
        ("{\"v\":5} x", None),
        ("{}", None),
        ("abc", None),
    ] {
        assert_eq!(cursor_version(Some(&text(json))), version, "{json}");
    }
    assert_eq!(cursor_version(Some(" ")), None);
    assert_eq!(cursor_version(None), None);
}

#[test]
fn a_class_is_any_of_a_transaction_s_or_its_first() {
    let class = |only_first: Option<bool>| {
        let filter = json!({"class": "Transfer", "match_only_most_specific": only_first});
        search_of(json!({"manifest_class_filter": filter}))
            .unwrap()
            .all
    };
    let code = radixd_manifest::ManifestClass::Transfer.code();
    let any = vec![Marker::Class(code)];
    assert!(class(None).contains(&any));
    assert!(class(Some(false)).contains(&any));
    let first = class(Some(true));
    assert!(first.contains(&vec![Marker::MostSpecificClass(code)]));
    assert!(!first.contains(&any));
}
