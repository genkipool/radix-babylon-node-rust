#![allow(clippy::unwrap_used, clippy::indexing_slicing, reason = "tests")]

use radix_common::address::AddressBech32Encoder;
use radix_common::math::Decimal;
use radix_common::network::NetworkDefinition;
use radix_common::types::{EntityType, NodeId};
use radixd_index_store::{Batch, Store, Table, vault_balance_value};
use serde_json::{Value, json};

use super::super::tests::{index, node, post_to, with_server};

const VAULTS: &str = "/state/account-locker/page/vaults";
const TOUCHED: &str = "/state/account-lockers/touched-at";

struct Fixture {
    locker: String,
    account: String,
    pre_allocated: String,
    unknown: String,
    identity: String,
    no_entry: String,
    resources: [String; 3],
    vaults: [String; 3],
}

/// The index of `http::tests::index` (then at 51, its first round at 47) with a locker holding
/// vaults for an account (entry at 10; a fungible vault defined at 10, a non-fungible one at
/// 20 and a second fungible one at 20 after it; touched at 10, 20 and 40) and an entry for a
/// pre-allocated account (at 30, touched at 30).
fn lockers_index(dir: &std::path::Path) -> (Store, Fixture) {
    let (store, _) = index(dir);
    let enc = AddressBech32Encoder::new(&NetworkDefinition::stokenet());
    let addr = |n: &NodeId| enc.encode(n.as_bytes()).unwrap();
    let locker = node(EntityType::GlobalAccountLocker, 100);
    let account = node(EntityType::GlobalAccount, 101);
    let pre_allocated = node(EntityType::GlobalPreallocatedEd25519Account, 102);
    let unknown = node(EntityType::GlobalAccount, 103);
    let identity = node(EntityType::GlobalPreallocatedSecp256k1Identity, 104);
    let no_entry = node(EntityType::GlobalAccount, 111);
    let resources = [
        node(EntityType::GlobalFungibleResourceManager, 105),
        node(EntityType::GlobalNonFungibleResourceManager, 107),
        node(EntityType::GlobalFungibleResourceManager, 109),
    ];
    let vaults = [
        node(EntityType::InternalFungibleVault, 106),
        node(EntityType::InternalNonFungibleVault, 108),
        node(EntityType::InternalFungibleVault, 110),
    ];
    let mut rows = Batch::new(51, 51);
    for n in [&locker, &account, &no_entry] {
        rows.put(
            Table::GlobalEntity,
            n.as_bytes().to_vec(),
            5u64.to_be_bytes().to_vec(),
        );
    }
    let pair = |a: &NodeId| [locker.as_bytes(), a.as_bytes()].concat();
    let kv = node(EntityType::InternalKeyValueStore, 112);
    for (a, at) in [(&account, 10u64), (&pre_allocated, 30)] {
        rows.put(
            Table::LockerEntry,
            pair(a),
            [&at.to_be_bytes()[..], kv.as_bytes()].concat(),
        );
    }
    for (i, (v, p)) in [(10u64, 0u32), (20, 0), (20, 1)].into_iter().enumerate() {
        rows.put(
            Table::LockerVault,
            [&pair(&account)[..], &v.to_be_bytes(), &p.to_be_bytes()].concat(),
            [resources[i].as_bytes(), vaults[i].as_bytes()].concat(),
        );
    }
    for (i, (amount, at)) in [("1.5", 40u64), ("2", 20), ("3", 20)]
        .into_iter()
        .enumerate()
    {
        rows.put(
            Table::VaultBalance,
            vaults[i].as_bytes().to_vec(),
            vault_balance_value(Decimal::try_from(amount).unwrap().attos().to_le_bytes(), at),
        );
    }
    for (a, at) in [
        (&account, 10u64),
        (&account, 20),
        (&account, 40),
        (&pre_allocated, 30),
    ] {
        rows.put(
            Table::LockerTouch,
            [&pair(a)[..], &at.to_be_bytes()].concat(),
            Vec::new(),
        );
    }
    store.commit(&rows).unwrap();
    let fixture = Fixture {
        locker: addr(&locker),
        account: addr(&account),
        pre_allocated: addr(&pre_allocated),
        unknown: addr(&unknown),
        identity: addr(&identity),
        no_entry: addr(&no_entry),
        resources: resources.map(|n| addr(&n)),
        vaults: vaults.map(|n| addr(&n)),
    };
    (store, fixture)
}

fn errors(body: &Value) -> Vec<(String, String)> {
    body["details"]["validation_errors"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|e| {
            let path = e["path"].as_str().unwrap().to_owned();
            e["errors"]
                .as_array()
                .unwrap()
                .iter()
                .map(move |m| (path.clone(), m.as_str().unwrap().to_owned()))
        })
        .collect()
}

#[test]
fn the_vaults_page_answers_newest_first_with_balances_and_a_cursor() {
    let dir = tempfile::tempdir().unwrap();
    let (store, f) = lockers_index(dir.path());
    with_server(store, move |base| {
        let ask =
            json!({"locker_address": f.locker, "account_address": f.account, "limit_per_page": 2});
        let (status, page) = post_to(base, VAULTS, &ask);
        assert_eq!(status, 200, "{page}");
        assert_eq!(page["ledger_state"]["state_version"], 51);
        assert_eq!(page["locker_address"], f.locker);
        assert_eq!(page["account_address"], f.account);
        assert!(page.get("total_count").is_none());
        assert_eq!(
            page["items"],
            json!([
                {"type": "Fungible", "amount": "3", "resource_address": f.resources[2],
                 "vault_address": f.vaults[2], "last_updated_at_state_version": 20},
                {"type": "NonFungible", "total_count": 2, "resource_address": f.resources[1],
                 "vault_address": f.vaults[1], "last_updated_at_state_version": 20},
            ])
        );
        let cursor = page["next_cursor"].as_str().unwrap().to_owned();
        let (status, next) = post_to(
            base,
            VAULTS,
            &json!({"locker_address": f.locker, "account_address": f.account, "limit_per_page": 2,
                    "cursor": cursor, "at_ledger_state": {"state_version": 51}}),
        );
        assert_eq!(status, 200, "{next}");
        assert_eq!(
            next["items"],
            json!([{"type": "Fungible", "amount": "1.5", "resource_address": f.resources[0],
                    "vault_address": f.vaults[0], "last_updated_at_state_version": 40}])
        );
        assert!(next.get("next_cursor").is_none());
        // A pre-allocated account's entry with no vaults: an empty page.
        let (status, empty) = post_to(
            base,
            VAULTS,
            &json!({"locker_address": f.locker, "account_address": f.pre_allocated}),
        );
        assert_eq!((status, &empty["items"]), (200, &json!([])), "{empty}");
    });
}

#[test]
fn the_vaults_page_refuses_as_the_gateway() {
    let dir = tempfile::tempdir().unwrap();
    let (store, f) = lockers_index(dir.path());
    with_server(store, move |base| {
        let ask = |locker: &str, account: &str| {
            post_to(
                base,
                VAULTS,
                &json!({"locker_address": locker, "account_address": account}),
            )
        };
        let (status, body) = ask(&f.unknown, &f.account);
        assert_eq!(
            (status, body["details"]["type"].as_str()),
            (404, Some("EntityNotFoundError"))
        );
        assert_eq!(body["details"]["address"], f.unknown);
        let (status, body) = ask(&f.account, &f.account);
        assert_eq!(
            (status, body["details"]["type"].as_str()),
            (400, Some("InvalidEntityError"))
        );
        let (status, body) = ask(&f.locker, &f.identity);
        assert_eq!(
            (status, body["details"]["type"].as_str()),
            (400, Some("InvalidEntityError"))
        );
        let (status, body) = ask(&f.locker, &f.unknown);
        assert_eq!(
            (status, body["details"]["type"].as_str()),
            (404, Some("EntityNotFoundError"))
        );
        let (status, body) = ask(&f.locker, &f.no_entry);
        assert_eq!(status, 404);
        assert_eq!(body["message"], "Account locker not found");
        assert_eq!(
            body["details"],
            json!({"locker_address": f.locker, "account_address": f.no_entry,
                   "type": "AccountLockerNotFoundError"})
        );
        // Validation: both addresses required and not empty, the page's rules.
        let (status, body) = post_to(
            base,
            VAULTS,
            &json!({"locker_address": "", "account_address": f.account, "limit_per_page": 0,
                    "cursor": "e30="}),
        );
        assert_eq!(status, 400);
        let got = errors(&body);
        for expected in [
            ("LockerAddress", "'Locker Address' must not be empty."),
            ("LimitPerPage", "'Limit Per Page' must be greater than '0'."),
            (
                "AtLedgerState",
                "AtLedgerState.StateVersion is required if cursor is provided",
            ),
        ] {
            assert!(
                got.contains(&(expected.0.to_owned(), expected.1.to_owned())),
                "{got:?}"
            );
        }
        let (status, body) = post_to(base, VAULTS, &json!({"locker_address": f.locker}));
        assert_eq!(status, 400);
        assert!(
            errors(&body).iter().any(|(p, _)| p == "account_address"),
            "{body}"
        );
    });
}

#[test]
fn touched_at_answers_in_definition_order_and_leaves_out_untouched_ones() {
    let dir = tempfile::tempdir().unwrap();
    let (store, f) = lockers_index(dir.path());
    with_server(store, move |base| {
        let pair = |l: &str, a: &str| json!({"locker_address": l, "account_address": a});
        let (status, body) = post_to(
            base,
            TOUCHED,
            &json!({"account_lockers": [
                pair(&f.locker, &f.account),
                pair(&f.locker, &f.pre_allocated),
                pair(&f.account, &f.locker),
                pair(&f.locker, &f.no_entry),
                pair(&f.locker, &f.account),
            ]}),
        );
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["ledger_state"]["state_version"], 51);
        // The Gateway's join reads its definitions in their order (the account's at 10, then
        // the pre-allocated one's at 30), each once per time it is asked.
        assert_eq!(
            body["items"],
            json!([
                {"locker_address": f.locker, "account_address": f.account,
                 "last_touched_at_state_version": 40},
                {"locker_address": f.locker, "account_address": f.account,
                 "last_touched_at_state_version": 40},
                {"locker_address": f.locker, "account_address": f.pre_allocated,
                 "last_touched_at_state_version": 30},
            ])
        );
        // At 47 (the index's first round): the same touches, all at or before it.
        let (status, then) = post_to(
            base,
            TOUCHED,
            &json!({"account_lockers": [pair(&f.locker, &f.account)],
                    "at_ledger_state": {"state_version": 47}}),
        );
        assert_eq!(status, 200, "{then}");
        assert_eq!(then["items"][0]["last_touched_at_state_version"], 40);
        let (status, body) = post_to(
            base,
            TOUCHED,
            &json!({"account_lockers": [pair(&f.locker, &f.account), pair(&f.unknown, &f.account)]}),
        );
        assert_eq!(status, 404);
        assert_eq!(body["details"]["address"], f.unknown);
    });
}

#[test]
fn touched_at_refuses_as_the_gateway() {
    let dir = tempfile::tempdir().unwrap();
    let (store, f) = lockers_index(dir.path());
    with_server(store, move |base| {
        let refused = |body: Value| {
            let (status, answer) = post_to(base, TOUCHED, &body);
            assert_eq!(status, 400, "{answer}");
            errors(&answer)
        };
        assert_eq!(
            refused(json!({"account_lockers": []})),
            vec![(
                "AccountLockers".to_owned(),
                "'Account Lockers' must not be empty.".to_owned()
            )]
        );
        assert_eq!(
            refused(json!({"account_lockers": [null]})),
            vec![(
                "AccountLockers[0]".to_owned(),
                "'Account Lockers' must not be empty.".to_owned()
            )]
        );
        let got = refused(json!({"account_lockers": [
            {"locker_address": f.locker, "account_address": "account_rdx1bad"}
        ]}));
        assert_eq!(
            got,
            vec![(
                "AccountLockers[0].AccountAddress".to_owned(),
                "'AccountLockers[0].AccountAddress' must be a valid Bech32M-encoded RadixAddress."
                    .to_owned()
            )]
        );
        let many: Vec<Value> = (0..101)
            .map(|_| json!({"locker_address": f.locker, "account_address": f.account}))
            .collect();
        assert_eq!(
            refused(json!({"account_lockers": many})),
            vec![(
                "AccountLockers.Count".to_owned(),
                "'Account Lockers Count' must be less than or equal to '100'.".to_owned()
            )]
        );
        assert!(!refused(json!({})).is_empty());
    });
}
