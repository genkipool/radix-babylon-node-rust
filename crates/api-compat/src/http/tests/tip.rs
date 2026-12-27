use super::*;
use radixd_index_store::Rows as _;

#[test]
fn behind_the_clock_reads_at_the_top_and_construction_are_refused_as_not_synced() {
    let dir = tempfile::tempdir().unwrap();
    let (store, address) = index(dir.path());
    // 1 minute and 31.5 seconds behind.
    with_server_at(
        store,
        Some(super::super::MAX_LAG),
        || ROUND_MS + 91_500,
        None,
        move |base| {
            let (status, body) = post(base, &json!({"address": address}));
            assert_eq!(status, 500, "{body}");
            assert_eq!(
                body["details"],
                json!({"type": "NotSyncedUpError", "request_type": "Read",
                       "current_sync_delay_seconds": 91, "max_allowed_sync_delay_seconds": 30})
            );
            assert_eq!(
                body["message"],
                "The Gateway API cannot return current results as its database is not \
                 sufficiently up to date with the Network's Ledger (it is currently 1 minute, \
                 31 seconds behind)"
            );
            let (status, body) = post_to(base, "/transaction/construction", &json!({}));
            assert_eq!(status, 500);
            assert_eq!(body["details"]["request_type"], "Construction");
            // A read at a version is not a read at the top: no lag check.
            let (status, _) = post(
                base,
                &json!({"address": address, "at_ledger_state": {"state_version": 50}}),
            );
            assert_eq!(status, 200);
        },
    );
    let dir = tempfile::tempdir().unwrap();
    let (store, address) = index(dir.path());
    // Exactly 30 s behind still answers.
    with_server_at(
        store,
        Some(super::super::MAX_LAG),
        || ROUND_MS + 30_000,
        None,
        move |base| {
            let (status, _) = post(base, &json!({"address": address}));
            assert_eq!(status, 200);
            let (status, body) = post_to(base, "/transaction/construction", &json!({}));
            assert_eq!(status, 200);
            assert_eq!(
                body,
                json!({"ledger_state": {"network": "stokenet", "state_version": 50,
                    "proposer_round_timestamp": "2025-12-08T22:56:07.89Z", "epoch": 9, "round": 4}})
            );
        },
    );
}

#[test]
fn a_quiet_network_is_not_an_index_behind() {
    // 91.5 s since the index's round, but the node had nothing newer, was level with the
    // network and was seen 2 s ago: answered. Anything else falls back to the clock.
    let now = ROUND_MS + 91_500;
    let cases: [(u64, Option<u64>, i64, u16); 6] = [
        (50, Some(50), now - 2_000, 200),
        (
            50,
            Some(50 + super::super::NODE_TARGET_SLACK),
            now - 2_000,
            200,
        ),
        (51, Some(51), now - 2_000, 500),
        (
            50,
            Some(51 + super::super::NODE_TARGET_SLACK),
            now - 2_000,
            500,
        ),
        (50, None, now - 2_000, 500),
        (
            50,
            Some(50),
            now - super::super::NODE_TIP_MAX_AGE_MS - 1,
            500,
        ),
    ];
    for (top, target, seen, want) in cases {
        let dir = tempfile::tempdir().unwrap();
        let (store, address) = index(dir.path());
        let tip = Arc::new(super::super::NodeTip::new());
        tip.record(top, target, seen);
        with_server_at(
            store,
            Some(super::super::MAX_LAG),
            || ROUND_MS + 91_500,
            Some(tip),
            move |base| {
                let (status, body) = post(base, &json!({"address": address}));
                assert_eq!(status, want, "{top} {target:?} {seen}: {body}");
                let (status, _) = post_to(base, "/transaction/construction", &json!({}));
                assert_eq!(status, want);
            },
        );
    }
    // Never seen: the clock decides.
    assert!(!super::super::NodeTip::default().level_with(50, ROUND_MS, now));
}

/// A node that has just started, or has no peers, gives its own top as its target however far
/// behind it is: past the longest quiet the clock decides, whatever the node says.
#[test]
fn an_old_ledger_is_not_a_quiet_network_whatever_the_node_says() {
    const LAST: i64 = ROUND_MS + super::super::MAX_QUIET_MS;
    let cases: [(fn() -> i64, u16); 2] = [(|| LAST, 200), (|| LAST + 1, 500)];
    for (clock, want) in cases {
        let dir = tempfile::tempdir().unwrap();
        let (store, address) = index(dir.path());
        let tip = Arc::new(super::super::NodeTip::new());
        tip.record(50, Some(50), clock());
        let max_lag = Some(super::super::MAX_LAG);
        with_server_at(store, max_lag, clock, Some(tip), move |base| {
            let (status, body) = post(base, &json!({"address": address}));
            assert_eq!(status, want, "{body}");
            let (status, _) = post_to(base, "/transaction/construction", &json!({}));
            assert_eq!(status, want);
        });
    }
}

#[test]
fn a_bad_at_ledger_state_is_refused_never_read_as_the_top() {
    let dir = tempfile::tempdir().unwrap();
    let (store, address) = index(dir.path());
    with_server(store, move |base| {
        let at = |selector: Value| json!({"address": address, "at_ledger_state": selector});
        for (selector, path) in [
            (json!({"state_version": 0}), "AtLedgerState.StateVersion"),
            (json!({"state_version": -5}), "AtLedgerState.StateVersion"),
            // Read as 2 (rounded half to even), a version the index has no state for.
            (json!({"state_version": 1.5}), "AtLedgerState"),
            // Newtonsoft's error, keyed with the member after its path.
            (
                json!({"state_version": 18_446_744_073_709_551_615u64}),
                "at_ledger_state.state_version.at_ledger_state",
            ),
            (
                json!({"state_version": 50, "epoch": 9}),
                "AtLedgerState.Epoch",
            ),
            (json!({}), "AtLedgerState"),
            (json!(50), "at_ledger_state"),
        ] {
            let (status, body) = post(base, &at(selector.clone()));
            assert_eq!(status, 400, "{selector}: {body}");
            assert_eq!(
                body["details"]["validation_errors"][0]["path"], path,
                "{selector}"
            );
        }
        // Null, and a version that is right (also as text, as Newtonsoft reads it), still
        // answer.
        let (status, _) = post(base, &at(Value::Null));
        assert_eq!(status, 200);
        let (status, body) = post(base, &at(json!({"state_version": "50"})));
        assert_eq!(
            (status, &body["ledger_state"]["state_version"]),
            (200, &json!(50))
        );
        let (status, body) = post(base, &at(json!({"state_version": 50})));
        assert_eq!(status, 200);
        assert_eq!(body["ledger_state"]["state_version"], 50);
    });
}

#[test]
fn a_timestamp_an_epoch_or_a_round_names_a_version_from_the_index_s_rounds() {
    let dir = tempfile::tempdir().unwrap();
    // One round row: epoch 9 round 4 from version 47, at 2025-12-08T22:56:07.890Z; tip 50.
    let (store, address) = index(dir.path());
    with_server(store, move |base| {
        let at = |selector: Value| json!({"address": address, "at_ledger_state": selector});
        for (selector, version) in [
            (json!({"timestamp": "2025-12-08T22:56:08Z"}), 50),
            (json!({"timestamp": "2025-12-08T22:56:07.890Z"}), 50),
            (json!({"epoch": 9, "round": 4}), 47),
        ] {
            let (status, body) = post(base, &at(selector.clone()));
            assert_eq!(status, 200, "{selector}: {body}");
            assert_eq!(body["ledger_state"]["state_version"], version, "{selector}");
        }
        for (selector, path, message) in [
            // Before the first round the index keeps: refused as any version before it.
            (
                json!({"timestamp": "2025-12-08T22:56:07Z"}),
                "AtLedgerState",
                "",
            ),
            (json!({"epoch": 9}), "AtLedgerState", ""),
            (json!({"epoch": 9, "round": 3}), "AtLedgerState", ""),
            // No such round or epoch yet: the Gateway's words.
            (
                json!({"epoch": 9, "round": 5}),
                "?",
                "Epoch 9 round 5 is beyond the end of the known ledger or invalid",
            ),
            (
                json!({"epoch": 10}),
                "?",
                "Epoch 10 is beyond the end of the known ledger or invalid",
            ),
        ] {
            let (status, body) = post(base, &at(selector.clone()));
            assert_eq!(status, 400, "{selector}: {body}");
            let error = &body["details"]["validation_errors"][0];
            assert_eq!(error["path"], path, "{selector}: {body}");
            if !message.is_empty() {
                assert_eq!(error["errors"][0], message, "{selector}");
                assert_eq!(body["message"], "One or more errors occurred");
            }
        }
    });
}

/// Seeded at 50, inside the round that began at 47: what 47 to 49 held is not known.
#[test]
fn an_index_seeded_inside_a_round_refuses_the_versions_of_that_round_before_the_seed() {
    let dir = tempfile::tempdir().unwrap();
    let (first, address) = index(&dir.path().join("from-47"));
    let store = Store::open(&dir.path().join("from-50"), false).unwrap();
    let mut rows = Batch::new(1, 49);
    for (key, value) in first.scan_prefix(Table::GlobalEntity, &[]).unwrap() {
        rows.put(Table::GlobalEntity, key, value);
    }
    store.commit(&rows).unwrap();
    let hash = Hash([1; 32]);
    let roots = LedgerHashes {
        state_root: hash,
        transaction_root: hash,
        receipt_root: hash,
    };
    let round = RoundInfo {
        epoch: 9,
        round: 4,
        proposer_timestamp_ms: 1_765_234_567_890,
    };
    store
        .commit(&seed_end(50, 45, &roots, (47, &round)).unwrap())
        .unwrap();
    store.commit(&Batch::new(51, 52)).unwrap();
    // The index tells the ledger's state from its seed to its last version, and no further.
    for (version, told) in [(49, false), (50, true), (52, true), (53, false)] {
        let state = crate::ledger_state_at(&store.view(), "stokenet", version).unwrap();
        assert_eq!(state.map(|s| s.state_version), told.then_some(version));
    }
    with_server(store, move |base| {
        for (selector, status) in [
            (json!({"state_version": 46}), 400),
            (json!({"state_version": 47}), 400),
            (json!({"state_version": 49}), 400),
            // The round's first transaction is 47, not the seed's version.
            (json!({"epoch": 9, "round": 4}), 400),
            (json!({"state_version": 50}), 200),
            (json!({"state_version": 51}), 200),
            (json!({"timestamp": "2025-12-08T22:56:08Z"}), 200),
        ] {
            let (got, body) = post(
                base,
                &json!({"address": address, "at_ledger_state": selector}),
            );
            assert_eq!(got, status, "{selector}: {body}");
        }
    });
}
